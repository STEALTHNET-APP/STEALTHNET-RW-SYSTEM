use super::*;
use crate::app_api::{ConfirmBy, Deletion, DeletionRequest};
use crate::email_change::EmailProofInput;
use crate::totp;
use sn_domain::ClientId;
use sn_domain::access::ClientChannel;
use sn_store::BonusMark;

const IP: &str = "203.0.113.5";
const OTHER_DEVICE: &str = "b1b2c3d4e5f60718";
const EMAIL: &str = "alex@example.com";

fn tap() -> DeletionRequest {
    DeletionRequest {
        confirm: true,
        ..DeletionRequest::default()
    }
}

fn with_password(password: &str) -> DeletionRequest {
    DeletionRequest {
        password: Some(password.to_string()),
        ..DeletionRequest::default()
    }
}

fn with_code(code: &str) -> DeletionRequest {
    DeletionRequest {
        code: Some(code.to_string()),
        ..DeletionRequest::default()
    }
}

fn marked(device: &str) -> GuestRequest {
    GuestRequest {
        fingerprint: Some("отпечаток-телефона".into()),
        ..request(device)
    }
}

fn cabinet(client_id: ClientId) -> ClientPrincipal {
    ClientPrincipal {
        client_id,
        channel: ClientChannel::Cabinet,
        full_access: true,
        session_id: None,
    }
}

async fn delete(kit: &Kit, me: &ClientPrincipal, request: &DeletionRequest) -> AppResult<Deletion> {
    kit.services
        .app_api()
        .delete_account(me, request, &meta(IP))
        .await
}

async fn deleted(kit: &Kit, me: &ClientPrincipal, request: &DeletionRequest) {
    let done = delete(kit, me, request).await.unwrap();
    assert_eq!(done, Deletion::Deleted);
    assert!(gone(kit, me.client_id).await);
}

async fn gone(kit: &Kit, client_id: ClientId) -> bool {
    let mut conn = kit.services.store().conn().await.unwrap();
    matches!(
        conn.clients().get(client_id).await,
        Err(StoreError::NotFound(_))
    )
}

async fn guest(kit: &Kit, device: &str) -> (Entered, ClientPrincipal) {
    let entered = enter(kit, device, IP).await;
    let me = principal(kit, &entered.login.token).await;
    (entered, me)
}

async fn account(
    kit: &Kit,
    letters: &Letters,
    device: &str,
    password: Option<&str>,
) -> (Entered, ClientPrincipal) {
    let (entered, me) = guest(kit, device).await;
    let app = kit.services.app_api();
    app.register_account(&me, EMAIL, password, &meta(IP))
        .await
        .unwrap();
    app.confirm_account(&me, &last_code(letters), None, &meta(IP))
        .await
        .unwrap();
    (entered, me)
}

async fn deletions(kit: &Kit) -> Vec<(String, Option<i64>, Option<i64>)> {
    let mut conn = kit.services.store().conn().await.unwrap();
    sqlx::query_as(
        "SELECT actor_kind, actor_id, entity_id FROM audit_log \
         WHERE action = 'client.deleted' ORDER BY id",
    )
    .fetch_all(conn.conn())
    .await
    .unwrap()
}

fn denied(entered: &Entered) -> Option<&str> {
    entered.status.subscription.trial_denied_reason.as_deref()
}

#[tokio::test]
async fn гость_удаляет_аккаунт_и_второй_подарок_не_получает() {
    let Some(kit) = app_kit().await else { return };
    let app = kit.services.app_api();
    let who = meta(IP);
    let first = app.guest_login(&marked(DEVICE), &who).await.unwrap();
    let me = principal(&kit, &first.login.token).await;
    let terms = app.deletion_terms(&me).await.unwrap();
    assert_eq!(
        serde_json::to_value(&terms).unwrap(),
        serde_json::json!({
            "confirm_by": "confirm",
            "email": null,
            "telegram_linked": false,
            "subscription_expires_at": super::super::moment(first.status.subscription.expires_at.unwrap()),
            "autorenew": false,
            "balance": 0,
            "currency": "USD",
        })
    );
    let refusal = refused(delete(&kit, &me, &DeletionRequest::default()).await);
    assert_eq!(
        (refusal.status, refusal.code.as_ref()),
        (400, "invalid_request")
    );
    assert_eq!(refusal.extra["fields"], serde_json::json!(["confirm"]));
    assert_eq!(kit.remna.users().len(), 1);
    assert!(!gone(&kit, me.client_id).await);

    deleted(&kit, &me, &tap()).await;
    assert!(kit.remna.users().is_empty(), "{:?}", kit.remna.users());
    assert!(matches!(
        kit.services.auth().app_session(&first.login.token).await,
        Err(ServiceError::Unauthorized)
    ));
    for table in ["app_devices", "client_sessions", "client_identities"] {
        assert_eq!(count(&kit, table).await, 0, "{table}");
    }
    assert_eq!(
        deletions(&kit).await,
        vec![(
            "client".to_string(),
            Some(me.client_id.0),
            Some(me.client_id.0)
        )]
    );

    let again = app.guest_login(&marked(DEVICE), &who).await.unwrap();
    assert!(again.created);
    assert_ne!(again.status.user_id, first.status.user_id);
    assert_eq!(again.status.subscription.status, "expired");
    assert_eq!(denied(&again), Some(DENIED_DEVICE));
    let same_phone = app
        .guest_login(&marked(OTHER_DEVICE), &meta("198.51.100.9"))
        .await
        .unwrap();
    assert!(same_phone.created);
    assert_eq!(denied(&same_phone), Some(DENIED_DEVICE));

    let me = principal(&kit, &again.login.token).await;
    deleted(&kit, &me, &tap()).await;
    let third = app.guest_login(&marked(DEVICE), &who).await.unwrap();
    assert!(third.created);
    assert_eq!(
        denied(&third),
        Some(DENIED_DEVICE),
        "второе удаление отметку не стирает"
    );
    assert!(kit.remna.users().is_empty());

    let by = Actor::Admin(admin(&kit).await);
    kit.services.set_remna(Some(kit.remna.clone()));
    kit.services
        .clients()
        .delete(third.login.principal.client_id, by)
        .await
        .unwrap();
    let fresh = app.guest_login(&marked(DEVICE), &who).await.unwrap();
    assert_eq!(
        fresh.status.subscription.status, "trial",
        "после удаления в админке подарок снова доступен"
    );
    kit.db.cleanup().await;
}

#[tokio::test]
async fn удаление_не_обходит_предел_подарков_с_одного_адреса() {
    let Some(kit) = app_kit().await else { return };
    configure(&kit, serde_json::json!({ "trials_per_ip": 2 })).await;
    for device in ["aaaaaaaaaaaaaaa1", "aaaaaaaaaaaaaaa2"] {
        let (entered, me) = guest(&kit, device).await;
        assert_eq!(entered.status.subscription.status, "trial");
        deleted(&kit, &me, &tap()).await;
    }
    let (third, _) = guest(&kit, "aaaaaaaaaaaaaaa3").await;
    assert_eq!(denied(&third), Some(DENIED_ADDRESS));
    let elsewhere = enter(&kit, "aaaaaaaaaaaaaaa4", "203.0.113.6").await;
    assert_eq!(elsewhere.status.subscription.status, "trial");
    {
        let mut conn = kit.services.store().conn().await.unwrap();
        sqlx::query("UPDATE app_device_marks SET trial_at = trial_at - interval '25 hours'")
            .execute(conn.conn())
            .await
            .unwrap();
    }
    let (later, me) = guest(&kit, "aaaaaaaaaaaaaaa5").await;
    assert_eq!(later.status.subscription.status, "trial");
    deleted(&kit, &me, &tap()).await;
    let clients = kit.services.clients();
    assert_eq!(clients.forget_left_networks().await.unwrap(), 2);
    let addresses: i64 = {
        let mut conn = kit.services.store().conn().await.unwrap();
        sqlx::query_scalar("SELECT count(*) FROM app_device_marks WHERE network_hash IS NOT NULL")
            .fetch_one(conn.conn())
            .await
            .unwrap()
    };
    assert_eq!(addresses, 1, "адрес помним не дольше суток");
    assert_eq!(clients.forget_left_networks().await.unwrap(), 0);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn кабинет_с_паролем_удаляется_только_по_паролю() {
    let Some(kit) = app_kit().await else { return };
    let letters = mailbox(&kit, serde_json::json!({ "login": "password" })).await;
    let (_, me) = account(&kit, &letters, DEVICE, Some(PASSWORD)).await;
    let app = kit.services.app_api();
    let terms = app.deletion_terms(&me).await.unwrap();
    assert_eq!(
        (terms.confirm_by, terms.email.as_deref()),
        (ConfirmBy::Password, Some(EMAIL))
    );
    let sent = letters.lock().unwrap().len();
    for (request, expected) in [
        (DeletionRequest::default(), "password_required"),
        (tap(), "password_required"),
        (with_code("123456"), "password_required"),
        (with_password("другой-пароль-123"), "wrong_password"),
    ] {
        let refusal = refused(delete(&kit, &me, &request).await);
        assert_eq!((refusal.status, refusal.code.as_ref()), (400, expected));
    }
    assert!(!gone(&kit, me.client_id).await);
    assert_eq!(letters.lock().unwrap().len(), sent, "письма не нужны");
    deleted(&kit, &me, &with_password(PASSWORD)).await;
    for table in ["client_passwords", "client_identities", "app_devices"] {
        assert_eq!(count(&kit, table).await, 0, "{table}");
    }

    let who = meta("203.0.113.9");
    let next = enter(&kit, OTHER_DEVICE, "203.0.113.9").await;
    assert_eq!(next.status.subscription.status, "trial", "другой телефон");
    let me = principal(&kit, &next.login.token).await;
    app.register_account(&me, EMAIL, Some(PASSWORD), &who)
        .await
        .unwrap();
    let state = app
        .confirm_account(&me, &last_code(&letters), None, &who)
        .await
        .unwrap();
    assert_eq!(state.email.as_deref(), Some(EMAIL), "почта свободна");
    kit.db.cleanup().await;
}

#[tokio::test]
async fn кабинет_без_пароля_удаляется_кодом_из_письма() {
    let Some(kit) = app_kit().await else { return };
    let letters = mailbox(&kit, serde_json::json!({ "login": "code" })).await;
    let (_, me) = account(&kit, &letters, DEVICE, None).await;
    let app = kit.services.app_api();
    let auth = kit.services.auth();
    let who = meta(IP);
    let terms = app.deletion_terms(&me).await.unwrap();
    assert_eq!(terms.confirm_by, ConfirmBy::EmailCode);

    auth.email_proof_start(&me, &who).await.unwrap();
    let foreign = last_code(&letters);
    assert_eq!(
        code(delete(&kit, &me, &with_code(&foreign)).await),
        "code_invalid",
        "код для смены почты не удаляет аккаунт"
    );

    let sent = letters.lock().unwrap().len();
    kit.remna.fail_on("internal_squads", Fault::Unavailable);
    assert_eq!(code(delete(&kit, &me, &tap()).await), "vpn_unavailable");
    assert_eq!(letters.lock().unwrap().len(), sent, "письмо не ушло зря");
    let Deletion::CodeSent(start) = delete(&kit, &me, &tap()).await.unwrap() else {
        panic!("сначала код из письма")
    };
    assert_eq!(start.email, EMAIL);
    assert!(start.expires_at > Utc::now());
    let letter = readable(letters.lock().unwrap().last().unwrap());
    assert!(letter.contains("Код для удаления аккаунта"), "{letter}");
    let right = last_code(&letters);
    let proof = EmailProofInput {
        password: None,
        code: Some(&right),
    };
    let change = auth
        .email_change_start(&me, "new@example.com", proof, &who)
        .await;
    assert_eq!(
        change.unwrap_err().code(),
        "auth.code_invalid",
        "код для удаления не меняет почту"
    );
    let wrong = if right == "000000" {
        "111111"
    } else {
        "000000"
    };
    assert_eq!(
        code(delete(&kit, &me, &with_code(wrong)).await),
        "code_invalid"
    );
    kit.remna.fail_on("internal_squads", Fault::Unavailable);
    assert_eq!(
        code(delete(&kit, &me, &with_code(&right)).await),
        "vpn_unavailable"
    );
    assert!(!gone(&kit, me.client_id).await);
    let spaced = format!(" {} {} ", &right[..3], &right[3..]);
    deleted(&kit, &me, &with_code(&spaced)).await;
    assert!(kit.remna.users().is_empty());
    assert_eq!(count(&kit, "client_login_requests").await, 0);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn без_почты_в_панели_кабинет_без_пароля_удаляется_подтверждением() {
    let Some(kit) = app_kit().await else { return };
    let letters = mailbox(&kit, serde_json::json!({ "login": "code" })).await;
    let (_, me) = account(&kit, &letters, DEVICE, None).await;
    kit.services
        .modules()
        .set_enabled(kit.services.store(), ModuleId::Mail, false, None)
        .await
        .unwrap();
    let app = kit.services.app_api();
    let terms = app.deletion_terms(&me).await.unwrap();
    assert_eq!(terms.confirm_by, ConfirmBy::Confirm);
    assert_eq!(
        code(delete(&kit, &me, &with_code("123456")).await),
        "invalid_request"
    );
    deleted(&kit, &me, &tap()).await;
    kit.db.cleanup().await;
}

#[tokio::test]
async fn при_включённом_втором_шаге_нужен_код_из_приложения() {
    let Some(kit) = app_kit().await else { return };
    let letters = mailbox(&kit, serde_json::json!({ "login": "password" })).await;
    let (_, me) = account(&kit, &letters, DEVICE, Some(PASSWORD)).await;
    let auth = kit.services.auth();
    let setup = auth.client_totp_setup(me.client_id).await.unwrap();
    let shown = |at: DateTime<Utc>| {
        let key = totp::base32_decode(&setup.secret).unwrap();
        let step = (at.timestamp() / totp::STEP_SECONDS) as u64;
        totp::code_at(&key, step, totp::DIGITS).unwrap()
    };
    auth.client_totp_enable(me.client_id, &setup.secret, &shown(Utc::now()))
        .await
        .unwrap();
    let app = kit.services.app_api();
    let terms = app.deletion_terms(&me).await.unwrap();
    assert_eq!(terms.confirm_by, ConfirmBy::AppCode);
    assert_eq!(
        code(delete(&kit, &me, &with_password(PASSWORD)).await),
        "code_required"
    );
    let next = shown(Utc::now() + Duration::seconds(30));
    let wrong: String = next
        .chars()
        .map(|digit| if digit == '9' { '0' } else { '9' })
        .collect();
    assert_eq!(
        code(delete(&kit, &me, &with_code(&wrong)).await),
        "code_invalid"
    );
    assert!(!gone(&kit, me.client_id).await);
    deleted(
        &kit,
        &me,
        &with_code(&shown(Utc::now() + Duration::seconds(30))),
    )
    .await;
    kit.db.cleanup().await;
}

#[tokio::test]
async fn без_ответа_remnawave_аккаунт_остаётся_целым_и_повтор_удаляет() {
    let Some(kit) = app_kit().await else { return };
    let (entered, me) = guest(&kit, DEVICE).await;
    for method in ["internal_squads", "delete_user"] {
        kit.remna.fail_on(method, Fault::Unavailable);
        let refusal = refused(delete(&kit, &me, &tap()).await);
        assert_eq!(
            (refusal.status, refusal.code.as_ref()),
            (503, "vpn_unavailable"),
            "{method}"
        );
        assert!(!gone(&kit, me.client_id).await);
        assert_eq!(kit.remna.users().len(), 1);
        let state = kit
            .services
            .app_api()
            .status(session(&kit, &entered.login.token).await.viewer(), None)
            .await
            .unwrap();
        assert_eq!(state.subscription.status, "trial");
    }
    assert_eq!(count(&kit, "app_device_marks").await, 0);
    deleted(&kit, &me, &tap()).await;
    assert!(kit.remna.users().is_empty());
    kit.db.cleanup().await;
}

#[tokio::test]
async fn одновременные_запросы_удаляют_аккаунт_один_раз() {
    let Some(kit) = app_kit().await else { return };
    let (_, me) = guest(&kit, DEVICE).await;
    let tapped = tap();
    let (a, b, c) = tokio::join!(
        delete(&kit, &me, &tapped),
        delete(&kit, &me, &tapped),
        delete(&kit, &me, &tapped)
    );
    for done in [a, b, c] {
        assert_eq!(done.unwrap(), Deletion::Deleted);
    }
    assert_eq!(deletions(&kit).await.len(), 1);
    assert!(kit.remna.users().is_empty());
    kit.db.cleanup().await;
}

#[tokio::test]
async fn удаление_доходит_до_конца_даже_если_приложение_закрыли() {
    let Some(kit) = app_kit().await else { return };
    let (_, me) = guest(&kit, DEVICE).await;
    let services = kit.services.clone();
    let who = me.clone();
    let request = tokio::spawn(async move {
        services
            .app_api()
            .delete_account(&who, &tap(), &meta(IP))
            .await
            .map_err(AppError::refusal)
    });
    while kit.remna.calls_of("delete_user").is_empty() && !request.is_finished() {
        tokio::task::yield_now().await;
    }
    request.abort();
    let _ = request.await;
    for _ in 0..200 {
        if gone(&kit, me.client_id).await {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert!(gone(&kit, me.client_id).await);
    assert_eq!(deletions(&kit).await.len(), 1);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn оплаченный_и_не_выданный_заказ_сначала_выдаётся() {
    let Some(kit) = app_kit().await else { return };
    let single = plan_for(&kit, "Одно устройство", 1).await;
    let (_, me) = guest(&kit, DEVICE).await;
    let app = kit.services.app_api();
    let bought = app
        .pay(me.client_id, &buy(&single, 30), None)
        .await
        .unwrap();
    mark_paid(&kit, bought.payment_id.unwrap()).await;
    let refusal = refused(delete(&kit, &me, &tap()).await);
    assert_eq!(
        (refusal.status, refusal.code.as_ref()),
        (409, "payment_in_progress")
    );
    let straight = kit.services.clients().delete_own(me.client_id).await;
    assert_eq!(
        straight.unwrap_err().code(),
        crate::clients::DELIVERY_UNDERWAY,
        "и если оплата пришла уже после проверки"
    );
    assert!(!gone(&kit, me.client_id).await);
    assert_eq!(kit.remna.users().len(), 1);
    deliver(&kit, bought.order_id).await;

    let charging: i64 = {
        let mut conn = kit.services.store().conn().await.unwrap();
        sqlx::query_scalar(
            "INSERT INTO payments (order_id, client_id, provider, method, status, amount_minor, currency) \
             SELECT order_id, client_id, provider, $2, 'pending', amount_minor, currency \
             FROM payments WHERE client_id = $1 LIMIT 1 RETURNING id",
        )
        .bind(me.client_id.0)
        .bind(crate::autorenew::AUTORENEW_METHOD)
        .fetch_one(conn.conn())
        .await
        .unwrap()
    };
    assert_eq!(
        code(delete(&kit, &me, &tap()).await),
        "payment_in_progress",
        "карту как раз списывают"
    );
    {
        let mut conn = kit.services.store().conn().await.unwrap();
        sqlx::query(
            "UPDATE payments SET created_at = created_at - interval '2 hours' WHERE id = $1",
        )
        .bind(charging)
        .execute(conn.conn())
        .await
        .unwrap();
    }
    deleted(&kit, &me, &tap()).await;
    assert!(kit.remna.users().is_empty());
    let kept: i64 = {
        let mut conn = kit.services.store().conn().await.unwrap();
        sqlx::query_scalar("SELECT count(*) FROM payments WHERE client_id = $1 AND status = 'paid'")
            .bind(me.client_id.0)
            .fetch_one(conn.conn())
            .await
            .unwrap()
    };
    assert_eq!(kept, 1, "записи об оплатах остаются для учёта");
    kit.db.cleanup().await;
}

#[tokio::test]
async fn зависшая_выдача_не_запрещает_удаление_навсегда() {
    let Some(kit) = app_kit().await else { return };
    let single = plan_for(&kit, "Одно устройство", 1).await;
    let (_, me) = guest(&kit, DEVICE).await;
    let app = kit.services.app_api();
    let bought = app
        .pay(me.client_id, &buy(&single, 30), None)
        .await
        .unwrap();
    mark_paid(&kit, bought.payment_id.unwrap()).await;
    assert_eq!(code(delete(&kit, &me, &tap()).await), "payment_in_progress");
    {
        let mut conn = kit.services.store().conn().await.unwrap();
        sqlx::query("UPDATE orders SET paid_at = paid_at - interval '2 hours'")
            .execute(conn.conn())
            .await
            .unwrap();
    }
    deleted(&kit, &me, &tap()).await;
    kit.db.cleanup().await;
}

#[tokio::test]
async fn неоплаченный_счёт_закрывается_и_в_кассе() {
    let Some(kit) = app_kit().await else { return };
    let single = plan_for(&kit, "Одно устройство", 1).await;
    let (_, me) = guest(&kit, DEVICE).await;
    let app = kit.services.app_api();
    app.pay(me.client_id, &buy(&single, 30), None)
        .await
        .unwrap();
    let issued = format!(
        "tp-{}",
        kit.pay.invoices.lock().unwrap().last().unwrap().payment_id
    );
    deleted(&kit, &me, &tap()).await;
    assert_eq!(*kit.pay.canceled.lock().unwrap(), vec![issued]);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn клиент_бота_видит_что_потеряет_и_удаляется_вместе_с_подпиской() {
    let Some(kit) = app_kit().await else { return };
    let tariff = standard(&kit.services).await;
    let id = client(&kit.services, 9_300_001).await;
    let held = provision(&kit, id, &tariff, 30).await;
    credit(&kit.services, id, 15_050).await;
    let left = balance(&kit.services, id).await;
    let me = cabinet(id);
    let app = kit.services.app_api();
    let terms = app.deletion_terms(&me).await.unwrap();
    assert_eq!(terms.confirm_by, ConfirmBy::Confirm);
    assert!(terms.telegram_linked);
    assert_eq!(terms.email, None);
    assert_eq!(terms.subscription_expires_at, held.mirror.expire_at);
    assert_eq!(terms.balance.as_f64(), Some(left as f64 / 100.0));
    assert!(terms.autorenew, "у новых подписок оно включено сразу");
    {
        let mut conn = kit.services.store().conn().await.unwrap();
        sqlx::query("UPDATE subscriptions SET autorenew_enabled = false WHERE id = $1")
            .bind(held.id.0)
            .execute(conn.conn())
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO channel_bonuses (client_id, telegram_id, chat_id, amount_minor, currency) \
             VALUES ($1, 9300001, -100, 500, 'USD')",
        )
        .bind(id.0)
        .execute(conn.conn())
        .await
        .unwrap();
    }
    assert!(!app.deletion_terms(&me).await.unwrap().autorenew);
    deleted(&kit, &me, &tap()).await;
    assert!(kit.remna.users().is_empty());

    let back = client(&kit.services, 9_300_001).await;
    assert_ne!(back, id);
    assert_eq!(balance(&kit.services, back).await, 0);
    let mut conn = kit.services.store().conn().await.unwrap();
    let mut marks = conn.account_marks();
    assert!(
        marks
            .bonus_taken(BonusMark::Channel, 9_300_001)
            .await
            .unwrap()
    );
    assert!(
        !marks
            .bonus_taken(BonusMark::Channel, 9_300_002)
            .await
            .unwrap()
    );
    assert!(
        !marks
            .bonus_taken(BonusMark::Telegram, 9_300_001)
            .await
            .unwrap()
    );
    drop(conn);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn блокировка_во_время_удаления_оставляет_аккаунт() {
    let Some(kit) = app_kit().await else { return };
    let (_, me) = guest(&kit, DEVICE).await;
    let by = Actor::Admin(admin(&kit).await);
    kit.services.set_remna(Some(kit.remna.clone()));
    kit.services
        .clients()
        .block(me.client_id, Some("злоупотребление"), by)
        .await
        .unwrap();
    let refusal = refused(delete(&kit, &me, &tap()).await);
    assert_eq!((refusal.status, refusal.code.as_ref()), (403, "blocked"));
    let straight = kit.services.clients().delete_own(me.client_id).await;
    assert!(matches!(straight, Err(ServiceError::Forbidden)));
    assert!(!gone(&kit, me.client_id).await);
    assert_eq!(kit.remna.users().len(), 1);
    kit.db.cleanup().await;
}

async fn crossed<T: Send + 'static>(
    kit: &Kit,
    client_id: ClientId,
    removal: impl Future<Output = T> + Send + 'static,
) -> T {
    let single = plan_for(kit, "Одно устройство", 1).await;
    let bought = kit
        .services
        .app_api()
        .pay(client_id, &buy(&single, 30), None)
        .await
        .unwrap();
    let mut hook = kit.services.store().begin().await.unwrap();
    let invoice = hook
        .payments()
        .by_public_id(bought.payment_id.unwrap())
        .await
        .unwrap();
    hook.payments().lock(invoice.id).await.unwrap();
    let request = tokio::spawn(removal);
    let waiting = async || -> bool {
        sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM pg_stat_activity WHERE datname = current_database() \
             AND wait_event_type = 'Lock')",
        )
        .fetch_one(kit.services.store().pool())
        .await
        .unwrap()
    };
    while !waiting().await && !request.is_finished() {
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let locked = sqlx::query("SELECT id FROM clients WHERE id = $1 FOR KEY SHARE")
        .bind(client_id.0)
        .execute(hook.conn())
        .await;
    if locked.is_ok() {
        hook.commit().await.unwrap();
    } else {
        drop(hook);
    }
    request.await.unwrap()
}

#[tokio::test]
async fn встречная_запись_об_оплате_не_срывает_удаление() {
    let Some(kit) = app_kit().await else { return };
    let (_, me) = guest(&kit, DEVICE).await;
    let (services, who) = (kit.services.clone(), me.clone());
    let done = crossed(&kit, me.client_id, async move {
        services
            .app_api()
            .delete_account(&who, &tap(), &meta(IP))
            .await
            .map_err(AppError::refusal)
    })
    .await;
    assert_eq!(done.unwrap(), Deletion::Deleted);
    assert!(gone(&kit, me.client_id).await);
    assert_eq!(deletions(&kit).await.len(), 1);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn встречная_запись_об_оплате_не_срывает_удаление_администратором() {
    let Some(kit) = app_kit().await else { return };
    let by = Actor::Admin(admin(&kit).await);
    let mut removed = Vec::new();
    for (device, bulk) in [(DEVICE, false), (OTHER_DEVICE, true)] {
        let (_, me) = guest(&kit, device).await;
        let (services, id) = (kit.services.clone(), me.client_id);
        crossed(&kit, id, async move {
            if bulk {
                let done = services.clients().delete_many(&[id], by).await.unwrap();
                assert!(done.failed.is_empty(), "{:?}", done.failed);
            } else {
                services.clients().delete(id, by).await.unwrap();
            }
        })
        .await;
        assert!(gone(&kit, id).await);
        removed.push(id);
        assert_eq!(deletions(&kit).await.len(), removed.len());
    }
    assert!(kit.remna.users().is_empty());
    kit.db.cleanup().await;
}

#[tokio::test]
async fn частые_попытки_удаления_ограничены() {
    let Some(kit) = app_kit().await else { return };
    let (_, me) = guest(&kit, DEVICE).await;
    for _ in 0..crate::limits::rules::APP_DELETE_CLIENT.limit {
        assert_eq!(
            code(delete(&kit, &me, &DeletionRequest::default()).await),
            "invalid_request"
        );
    }
    let refusal = refused(delete(&kit, &me, &tap()).await);
    assert_eq!(
        (refusal.status, refusal.code.as_ref()),
        (429, "rate_limited")
    );
    assert!(!gone(&kit, me.client_id).await);
    kit.db.cleanup().await;
}
