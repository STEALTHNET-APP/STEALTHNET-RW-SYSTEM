use super::mail::{code_in, configure_with, fake_smtp, readable};
use super::*;
use crate::access_code::{
    LINK_REQUIRED, LOGIN_AUDIT, NOT_LINKED, OFF, PASSWORD_NEEDED, SPENT_AUDIT, WRONG, code_hash,
};
use crate::auth::{CLIENT_SESSION_DAYS, ClientLogin, token_hash};
use crate::email_change::EMAIL_IN_USE;
use crate::telegram_link::TelegramLinkStatus;
use crate::two_factor::CabinetLogin;
use sn_domain::client::NewIdentity;
use sn_domain::settings::ClientAccess;
use sn_modules::catalog::mail::MailModule;
use sn_modules::catalog::oauth::OauthModule;
use sn_store::SessionScope;

const CODE: &str = "SN-7K4M-Q2XD-9HPA-RT6W-ZC3B";
const OTHER: &str = "SN-2B8C-NDXY-5QKV-T9WE-H4MR";
const TG: i64 = 5_093_118_422;
const IP: &str = "203.0.113.7";

async fn env() -> Option<Env> {
    let registry = ModuleRegistry::new(vec![Arc::new(MailModule), Arc::new(OauthModule)]).unwrap();
    let env = env_with_fallbacks(
        registry,
        EnvFallbacks {
            bot_token: Some("123456:TEST".into()),
            public_url: Some("https://vpn.example.com/".into()),
            ..EnvFallbacks::default()
        },
    )
    .await?;
    set_bot(&env.services).await;
    switch(&env.services, true).await;
    Some(env)
}

async fn switch(services: &Services, access_codes: bool) {
    let admin = owner(services).await;
    services
        .settings_ops()
        .update_client_access(
            &ClientAccess {
                access_codes,
                ..ClientAccess::default()
            },
            admin,
        )
        .await
        .unwrap();
}

async fn site_client(services: &Services, identities: &[NewIdentity]) -> ClientId {
    let mut tx = services.store().begin().await.unwrap();
    let client = tx
        .clients()
        .create(&sn_store::NewClient {
            locale: sn_domain::client::Locale::Ru,
            registration_source: RegistrationSource::Web,
            note: None,
        })
        .await
        .unwrap();
    for identity in identities {
        tx.clients()
            .add_identity(client.id, identity)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    client.id
}

async fn give_code(services: &Services, client: ClientId, code: &str) {
    let mut conn = services.store().conn().await.unwrap();
    sqlx::query(
        "INSERT INTO client_access_codes (code_hash, client_id, source) VALUES ($1, $2, 'stealthnet_software')",
    )
    .bind(&code_hash(code).unwrap()[..])
    .bind(client.0)
    .execute(conn.conn())
    .await
    .unwrap();
}

async fn spent(services: &Services, client: ClientId) -> bool {
    let mut conn = services.store().conn().await.unwrap();
    sqlx::query_scalar(
        "SELECT bool_and(used_at IS NOT NULL) FROM client_access_codes WHERE client_id = $1",
    )
    .bind(client.0)
    .fetch_one(conn.conn())
    .await
    .unwrap()
}

async fn scope_of(services: &Services, token: &str) -> String {
    let mut conn = services.store().conn().await.unwrap();
    sqlx::query_scalar("SELECT scope FROM client_sessions WHERE token_hash = $1")
        .bind(token_hash(token))
        .fetch_one(conn.conn())
        .await
        .unwrap()
}

fn session(login: CabinetLogin) -> ClientLogin {
    match login {
        CabinetLogin::Session(login) => login,
        CabinetLogin::TotpRequired(_) => panic!("ждали сессию, а нужен код из приложения"),
    }
}

async fn linking(services: &Services, token: &str) -> sn_domain::access::ClientPrincipal {
    services
        .auth()
        .client_session_allowing(token, &[SessionScope::LinkLogin])
        .await
        .unwrap()
}

#[tokio::test]
async fn код_пускает_только_к_привязке_и_гаснет_после_telegram() {
    let Some(env) = env().await else { return };
    let services = &env.services;
    let auth = services.auth();
    let client = site_client(services, &[]).await;
    assert!(!auth.access_codes_offered().await.unwrap());
    give_code(services, client, CODE).await;
    assert!(auth.access_codes_offered().await.unwrap());
    assert_eq!(code(auth.access_code_login(OTHER, &meta(IP)).await), WRONG);
    assert_eq!(
        code(auth.access_code_login("SN-7K4M", &meta(IP)).await),
        WRONG
    );

    let login = session(
        auth.access_code_login(" sn 7k4m q2xd 9hpa rt6w zc3b ", &meta(IP))
            .await
            .unwrap(),
    );
    assert!(!login.principal.full_access);
    assert_eq!(login.expires_at, start() + Duration::minutes(60));
    assert_eq!(scope_of(services, &login.token).await, "link_login");
    assert_eq!(code(auth.client_session(&login.token).await), LINK_REQUIRED);
    let me = linking(services, &login.token).await;
    assert_eq!(me.client_id, client);
    assert!(!me.full_access);
    let options = auth.access_link_options(&me).await.unwrap();
    assert!(options.telegram);
    assert!(!options.email);
    assert_eq!(
        code(auth.access_code_finish(&me, &meta(IP)).await),
        NOT_LINKED
    );
    assert!(!spent(services, client).await);

    let start_link = auth.access_link_telegram(&me, &meta(IP)).await.unwrap();
    let param = start_link
        .link
        .strip_prefix("https://t.me/stealth_vpn_bot?start=")
        .unwrap()
        .to_string();
    services
        .telegram_links()
        .confirm(&param, &profile(TG))
        .await
        .unwrap();
    assert!(spent(services, client).await);
    assert!(matches!(
        services
            .telegram_links()
            .status(&me, &start_link.poll_token, &meta(IP))
            .await
            .unwrap(),
        TelegramLinkStatus::Linked { .. }
    ));

    let full = auth.access_code_finish(&me, &meta(IP)).await.unwrap();
    assert!(full.principal.full_access);
    assert_ne!(full.token, login.token);
    assert_eq!(
        full.expires_at,
        start() + Duration::days(CLIENT_SESSION_DAYS)
    );
    assert!(auth.client_session(&full.token).await.unwrap().full_access);
    assert!(
        auth.client_session_allowing(&login.token, &[SessionScope::LinkLogin])
            .await
            .is_err()
    );
    assert_eq!(code(auth.access_code_login(CODE, &meta(IP)).await), WRONG);
    assert!(!auth.access_codes_offered().await.unwrap());

    let mut conn = services.store().conn().await.unwrap();
    let rows: Vec<(String, serde_json::Value, Option<String>)> = sqlx::query_as(
        "SELECT action, details, ip FROM audit_log WHERE action IN ($1, $2) ORDER BY id",
    )
    .bind(LOGIN_AUDIT)
    .bind(SPENT_AUDIT)
    .fetch_all(conn.conn())
    .await
    .unwrap();
    let actions: Vec<&str> = rows.iter().map(|r| r.0.as_str()).collect();
    assert_eq!(actions, [LOGIN_AUDIT, SPENT_AUDIT]);
    assert_eq!(rows[0].1["link"], true);
    assert_eq!(rows[0].2.as_deref(), Some(IP));
    assert_eq!(rows[1].1["via"], "telegram");
    let journal: String =
        sqlx::query_scalar("SELECT coalesce(string_agg(details::text, ' '), '') FROM audit_log")
            .fetch_one(conn.conn())
            .await
            .unwrap();
    let hash = hex::encode(code_hash(CODE).unwrap());
    assert!(!journal.contains("7K4M"));
    assert!(!journal.to_lowercase().contains(&hash));
    drop(conn);
    env.db.cleanup().await;
}

#[tokio::test]
async fn выключенный_вход_по_коду_не_виден_и_код_не_принимается() {
    let Some(env) = env().await else { return };
    let services = &env.services;
    let auth = services.auth();
    let client = site_client(services, &[]).await;
    give_code(services, client, CODE).await;
    assert!(auth.access_codes_offered().await.unwrap());
    switch(services, false).await;
    assert!(!auth.access_codes_offered().await.unwrap());
    assert_eq!(code(auth.access_code_login(CODE, &meta(IP)).await), OFF);
    assert_eq!(code(auth.access_code_login(OTHER, &meta(IP)).await), OFF);
    assert!(!spent(services, client).await);
    let mut conn = services.store().conn().await.unwrap();
    let sessions: i64 = sqlx::query_scalar("SELECT count(*) FROM client_sessions")
        .fetch_one(conn.conn())
        .await
        .unwrap();
    assert_eq!(sessions, 0);
    drop(conn);
    switch(services, true).await;
    assert!(auth.access_code_login(CODE, &meta(IP)).await.is_ok());
    env.db.cleanup().await;
}

#[tokio::test]
async fn у_клиента_со_своим_входом_код_сразу_открывает_кабинет_и_гаснет() {
    let Some(env) = env().await else { return };
    let services = &env.services;
    let auth = services.auth();
    let client = telegram_client(services, TG).await;
    give_code(services, client, CODE).await;
    let login = session(auth.access_code_login(CODE, &meta(IP)).await.unwrap());
    assert!(login.principal.full_access);
    assert_eq!(login.principal.client_id, client);
    assert_eq!(scope_of(services, &login.token).await, "full");
    assert!(spent(services, client).await);
    assert_eq!(code(auth.access_code_login(CODE, &meta(IP)).await), WRONG);
    env.db.cleanup().await;
}

#[tokio::test]
async fn блокировка_удаление_и_второй_фактор_действуют_при_входе_по_коду() {
    let Some(env) = env().await else { return };
    let services = &env.services;
    let auth = services.auth();
    let admin = owner(services).await;

    let blocked = site_client(services, &[]).await;
    give_code(services, blocked, CODE).await;
    {
        let mut conn = services.store().conn().await.unwrap();
        conn.clients()
            .set_status(blocked, ClientStatus::Blocked, None)
            .await
            .unwrap();
    }
    assert!(matches!(
        auth.access_code_login(CODE, &meta(IP)).await,
        Err(ServiceError::Forbidden)
    ));
    assert!(!spent(services, blocked).await);
    services
        .clients()
        .delete(blocked, Actor::Admin(admin))
        .await
        .unwrap();
    assert_eq!(code(auth.access_code_login(CODE, &meta(IP)).await), WRONG);

    let guarded = site_client(services, &[]).await;
    give_code(services, guarded, OTHER).await;
    let setup = auth.client_totp_setup(guarded).await.unwrap();
    auth.client_totp_enable(guarded, &setup.secret, &totp_code(&setup.secret, start()))
        .await
        .unwrap();
    let later = start() + Duration::minutes(2);
    env.clock.set(later);
    let CabinetLogin::TotpRequired(challenge) =
        auth.access_code_login(OTHER, &meta(IP)).await.unwrap()
    else {
        panic!("без кода из приложения пустили");
    };
    assert!(!spent(services, guarded).await);
    let login = auth
        .cabinet_totp_login(
            &challenge.challenge,
            &totp_code(&setup.secret, later),
            &meta(IP),
        )
        .await
        .unwrap();
    assert!(!login.principal.full_access);
    assert_eq!(scope_of(services, &login.token).await, "link_login");
    assert_eq!(code(auth.client_session(&login.token).await), LINK_REQUIRED);

    let access = |site_login| ClientAccess {
        site_login,
        ..ClientAccess::default()
    };
    services
        .settings_ops()
        .update_client_access(&access(false), admin)
        .await
        .unwrap();
    assert!(!auth.access_codes_offered().await.unwrap());
    assert_eq!(
        code(auth.access_code_login(OTHER, &meta(IP)).await),
        "auth.site_off"
    );
    env.db.cleanup().await;
}

#[tokio::test]
async fn попытки_входа_по_коду_ограничены_как_у_пароля() {
    let Some(env) = env().await else { return };
    let services = &env.services;
    let auth = services.auth();
    assert_eq!(rules::ACCESS_CODE_IP.limit, rules::EMAIL_VERIFY_IP.limit);
    assert_eq!(
        rules::ACCESS_CODE_IP.window_seconds,
        rules::EMAIL_VERIFY_IP.window_seconds
    );
    let client = site_client(services, &[]).await;
    give_code(services, client, CODE).await;
    for _ in 0..rules::ACCESS_CODE_IP.limit {
        assert_eq!(code(auth.access_code_login(OTHER, &meta(IP)).await), WRONG);
    }
    assert_eq!(
        code(auth.access_code_login(CODE, &meta(IP)).await),
        RATE_LIMITED
    );
    assert!(!spent(services, client).await);
    assert!(
        auth.access_code_login(CODE, &meta("198.51.100.9"))
            .await
            .is_ok()
    );
    env.db.cleanup().await;
}

#[tokio::test]
async fn почта_привязывается_кодом_из_письма_и_забирает_пустой_аккаунт() {
    let Some(env) = env().await else { return };
    let services = &env.services;
    let auth = services.auth();
    let admin = owner(services).await;
    let (port, letters) = fake_smtp().await;
    configure_with(services, admin, port, serde_json::json!({})).await;

    let empty = site_client(
        services,
        &[NewIdentity::new(IdentityKind::Email, "anna@mail.example", true).unwrap()],
    )
    .await;
    let busy = site_client(
        services,
        &[NewIdentity::new(IdentityKind::Email, "busy@mail.example", true).unwrap()],
    )
    .await;
    {
        let mut conn = services.store().conn().await.unwrap();
        sqlx::query(
            "INSERT INTO client_balances (client_id, wallet, currency, amount_minor) VALUES ($1, 'main', 'RUB', 500)",
        )
        .bind(busy.0)
        .execute(conn.conn())
        .await
        .unwrap();
    }
    let client = site_client(services, &[]).await;
    give_code(services, client, CODE).await;
    let login = session(auth.access_code_login(CODE, &meta(IP)).await.unwrap());
    let me = linking(services, &login.token).await;
    let options = auth.access_link_options(&me).await.unwrap();
    assert!(options.email);
    assert!(!options.password);

    assert_eq!(
        code(
            auth.access_link_email(&me, "busy@mail.example", None, &meta(IP))
                .await
        ),
        EMAIL_IN_USE
    );
    auth.access_link_email(&me, "Anna@Mail.Example", None, &meta(IP))
        .await
        .unwrap();
    let letter = readable(letters.lock().unwrap().last().unwrap());
    let sent = code_in(&letter);
    assert!(!spent(services, client).await);
    auth.access_link_email_confirm(&me, "anna@mail.example", &sent, None, &meta(IP))
        .await
        .unwrap();
    assert!(spent(services, client).await);
    let mut conn = services.store().conn().await.unwrap();
    let owner_now = conn
        .clients()
        .find_by_identity(IdentityKind::Email, "anna@mail.example")
        .await
        .unwrap()
        .map(|c| c.id);
    assert_eq!(owner_now, Some(client));
    let closed: bool =
        sqlx::query_scalar("SELECT NOT EXISTS (SELECT 1 FROM clients WHERE id = $1)")
            .bind(empty.0)
            .fetch_one(conn.conn())
            .await
            .unwrap();
    assert!(closed);
    drop(conn);
    let full = auth.access_code_finish(&me, &meta(IP)).await.unwrap();
    assert!(full.principal.full_access);
    env.db.cleanup().await;
}

#[tokio::test]
async fn при_входе_по_паролю_привязка_почты_просит_пароль() {
    let Some(env) = env().await else { return };
    let services = &env.services;
    let auth = services.auth();
    let admin = owner(services).await;
    let (port, letters) = fake_smtp().await;
    configure_with(
        services,
        admin,
        port,
        serde_json::json!({ "login": "password" }),
    )
    .await;
    let client = site_client(services, &[]).await;
    give_code(services, client, CODE).await;
    let login = session(auth.access_code_login(CODE, &meta(IP)).await.unwrap());
    let me = linking(services, &login.token).await;
    assert!(auth.access_link_options(&me).await.unwrap().password);
    for password in [None, Some("короткий")] {
        assert_eq!(
            code(
                auth.access_link_email(&me, "anna@mail.example", password, &meta(IP))
                    .await
            ),
            PASSWORD_NEEDED
        );
    }
    auth.access_link_email(&me, "anna@mail.example", Some("пароль-анны-1"), &meta(IP))
        .await
        .unwrap();
    let sent = code_in(&readable(letters.lock().unwrap().last().unwrap()));
    auth.access_link_email_confirm(
        &me,
        "anna@mail.example",
        &sent,
        Some("пароль-анны-1"),
        &meta(IP),
    )
    .await
    .unwrap();
    assert!(spent(services, client).await);
    auth.access_code_finish(&me, &meta(IP)).await.unwrap();
    let CabinetLogin::Session(again) = auth
        .email_password_login("anna@mail.example", "пароль-анны-1", &meta(IP))
        .await
        .unwrap()
    else {
        panic!("вход по паролю не прошёл");
    };
    assert_eq!(again.principal.client_id, client);
    env.db.cleanup().await;
}
