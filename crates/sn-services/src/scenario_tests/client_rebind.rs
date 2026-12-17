use super::*;
use crate::email_admin::EmailSet;
use crate::login_admin::{
    EMAIL_MOVED_AUDIT, TELEGRAM_INVALID, TELEGRAM_MISSING, TELEGRAM_MOVED_AUDIT,
    TELEGRAM_ONLY_LOGIN, TELEGRAM_REMOVED_AUDIT, TELEGRAM_SAME, TELEGRAM_SET_AUDIT,
    TEMPLATE_TELEGRAM_REMOVED, TEMPLATE_TELEGRAM_SET, TelegramSet, telegram_id,
};
use sn_domain::client::NewIdentity;
use sn_store::SessionChannel;

const TG: i64 = 5_093_118_422;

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

fn email(address: &str) -> NewIdentity {
    NewIdentity::new(IdentityKind::Email, address, true).unwrap()
}

async fn bot_client(services: &Services, telegram: i64) -> ClientId {
    let id = telegram_client(services, telegram).await;
    services.events().dispatch_pending(100).await.unwrap();
    id
}

async fn used(services: &Services, sql: &str, id: ClientId) {
    let mut conn = services.store().conn().await.unwrap();
    sqlx::query(sql)
        .bind(id.0)
        .execute(conn.conn())
        .await
        .unwrap();
}

async fn owner_of(services: &Services, kind: IdentityKind, value: &str) -> Option<ClientId> {
    let mut conn = services.store().conn().await.unwrap();
    conn.clients()
        .find_by_identity(kind, value)
        .await
        .unwrap()
        .map(|c| c.id)
}

async fn exists(services: &Services, id: ClientId) -> bool {
    let mut conn = services.store().conn().await.unwrap();
    sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM clients WHERE id = $1)")
        .bind(id.0)
        .fetch_one(conn.conn())
        .await
        .unwrap()
}

async fn session(services: &Services, client: ClientId, channel: SessionChannel) -> String {
    services
        .auth()
        .client_session_for(client, channel, &meta("203.0.113.9"), false)
        .await
        .unwrap()
        .token
}

async fn alive(services: &Services, token: &str) -> bool {
    services.auth().client_session(token).await.is_ok()
}

async fn audit(
    services: &Services,
    action: &str,
    client: ClientId,
) -> Vec<(serde_json::Value, Option<i64>)> {
    let mut conn = services.store().conn().await.unwrap();
    sqlx::query_as(
        "SELECT details, actor_id FROM audit_log WHERE action = $1 AND entity_id = $2 ORDER BY id",
    )
    .bind(action)
    .bind(client.0)
    .fetch_all(conn.conn())
    .await
    .unwrap()
}

async fn notices(services: &Services, template: &str, client: ClientId) -> Vec<serde_json::Value> {
    let mut conn = services.store().conn().await.unwrap();
    sqlx::query_scalar(
        "SELECT payload -> 'params' FROM jobs WHERE payload ->> 'template' = $1 \
         AND (payload ->> 'client_id')::bigint = $2 ORDER BY id",
    )
    .bind(template)
    .bind(client.0)
    .fetch_all(conn.conn())
    .await
    .unwrap()
}

async fn scalar(services: &Services, sql: &str, id: i64) -> i64 {
    let mut conn = services.store().conn().await.unwrap();
    sqlx::query_scalar(sql)
        .bind(id)
        .fetch_one(conn.conn())
        .await
        .unwrap()
}

fn saved(result: TelegramSet) -> (Option<String>, Option<ClientId>, Option<ClientId>) {
    match result {
        TelegramSet::Saved {
            previous,
            from_client,
            closed_client,
            ..
        } => (previous, from_client, closed_client),
        TelegramSet::Taken { owner } => panic!("Telegram занят клиентом {}", owner.client_id),
    }
}

#[tokio::test]
async fn telegram_id_проверяется_на_формат() {
    for bad in [
        "",
        " ",
        "abc",
        "0",
        "-5",
        "12 34",
        "+5093118422",
        "4503599627370496",
        "50931184220000000",
    ] {
        assert_eq!(
            telegram_id(bad).unwrap_err().code(),
            TELEGRAM_INVALID,
            "{bad}"
        );
    }
    assert_eq!(telegram_id(" 5093118422 ").unwrap(), TG);
    assert_eq!(telegram_id("4503599627370495").unwrap(), (1 << 52) - 1);
}

#[tokio::test]
async fn администратор_указывает_меняет_и_отвязывает_telegram() {
    let Some(env) = env().await else { return };
    let services = &env.services;
    let admin = Actor::Admin(owner(services).await);
    let ops = services.clients();
    let client = site_client(services, &[email("alexey@mail.example")]).await;
    let cabinet = session(services, client, SessionChannel::Cabinet).await;

    assert_eq!(
        code(ops.set_telegram(client, "не число", None, admin).await),
        TELEGRAM_INVALID
    );
    let (previous, from, closed) = saved(
        ops.set_telegram(client, &TG.to_string(), None, admin)
            .await
            .unwrap(),
    );
    assert_eq!((previous, from, closed), (None, None, None));
    assert_eq!(
        owner_of(services, IdentityKind::Telegram, &TG.to_string()).await,
        Some(client)
    );
    assert!(!alive(services, &cabinet).await);
    let set = notices(services, TEMPLATE_TELEGRAM_SET, client).await;
    assert_eq!(set.len(), 1);
    assert_eq!(set[0]["account"], format!("Telegram {TG}"));
    assert_eq!(set[0]["also_mail"], true);
    let entries = audit(services, TELEGRAM_SET_AUDIT, client).await;
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].0["telegram_id"], TG.to_string());
    assert_eq!(
        entries[0].1,
        Some(match admin {
            Actor::Admin(id) => id.0,
            _ => unreachable!(),
        })
    );
    let (entered, created) = services
        .clients()
        .ensure_telegram(&profile(TG), RegistrationSource::Bot, None)
        .await
        .unwrap();
    assert_eq!((entered.id, created), (client, false));

    assert_eq!(
        code(ops.set_telegram(client, &TG.to_string(), None, admin).await),
        TELEGRAM_SAME
    );
    let mini = session(services, client, SessionChannel::Miniapp).await;
    let (previous, _, _) = saved(
        ops.set_telegram(client, &(TG + 1).to_string(), None, admin)
            .await
            .unwrap(),
    );
    assert_eq!(previous, Some(TG.to_string()));
    assert!(!alive(services, &mini).await);
    assert_eq!(
        owner_of(services, IdentityKind::Telegram, &TG.to_string()).await,
        None
    );
    let entries = audit(services, TELEGRAM_SET_AUDIT, client).await;
    assert_eq!(entries[1].0["telegram_id_before"], TG.to_string());

    let removed = ops.remove_telegram(client, admin).await.unwrap();
    assert_eq!(removed.telegram_id, (TG + 1).to_string());
    assert_eq!(
        owner_of(services, IdentityKind::Telegram, &(TG + 1).to_string()).await,
        None
    );
    assert_eq!(
        audit(services, TELEGRAM_REMOVED_AUDIT, client).await.len(),
        1
    );
    let gone = notices(services, TEMPLATE_TELEGRAM_REMOVED, client).await;
    assert_eq!(gone.len(), 1);
    assert_eq!(gone[0]["provider"], "Telegram");
    assert_eq!(
        code(ops.remove_telegram(client, admin).await),
        TELEGRAM_MISSING
    );

    let only = bot_client(services, TG + 2).await;
    assert_eq!(
        code(ops.remove_telegram(only, admin).await),
        TELEGRAM_ONLY_LOGIN
    );
    assert_eq!(
        owner_of(services, IdentityKind::Telegram, &(TG + 2).to_string()).await,
        Some(only)
    );
    env.db.cleanup().await;
}

#[tokio::test]
async fn telegram_переносится_с_непустого_аккаунта_только_после_подтверждения() {
    let Some(env) = env().await else { return };
    let services = &env.services;
    let admin = Actor::Admin(owner(services).await);
    let ops = services.clients();
    let other = bot_client(services, TG).await;
    used(
        services,
        &format!(
            "INSERT INTO client_balances (client_id, wallet, currency, amount_minor) VALUES ($1, 'main', '{}', 15000)",
            services.settings().currency.code()
        ),
        other,
    )
    .await;
    used(
        services,
        "INSERT INTO client_bots (client_id, bot_id, unreachable) VALUES ($1, 777001, false)",
        other,
    )
    .await;
    used(
        services,
        "UPDATE clients SET bot_unreachable = true, bot_unreachable_by = 777001 WHERE id = $1",
        other,
    )
    .await;
    {
        let mut conn = services.store().conn().await.unwrap();
        conn.bot_state()
            .set_dialog(
                TG,
                &serde_json::json!({ "promo": "OLD" }),
                services.now() + Duration::minutes(30),
            )
            .await
            .unwrap();
    }
    let mini = session(services, other, SessionChannel::Miniapp).await;
    let client = site_client(services, &[email("alexey@mail.example")]).await;
    let cabinet = session(services, client, SessionChannel::Cabinet).await;

    let taken = ops
        .set_telegram(client, &TG.to_string(), None, admin)
        .await
        .unwrap();
    let TelegramSet::Taken { owner } = taken else {
        panic!("ожидался отказ с владельцем")
    };
    assert_eq!(owner.client_id, other);
    assert_eq!(owner.telegram_id.as_deref(), Some("5093118422"));
    assert_eq!(owner.telegram_username.as_deref(), Some("morozov_a"));
    assert_eq!(owner.name.as_deref(), Some("Алексей"));
    assert_eq!(owner.balance.minor, 15000);
    assert!(owner.other_logins.is_empty());
    assert!(!owner.closes);
    let wrong = ops
        .set_telegram(client, &TG.to_string(), Some(client), admin)
        .await
        .unwrap();
    assert!(matches!(wrong, TelegramSet::Taken { .. }));
    assert_eq!(
        owner_of(services, IdentityKind::Telegram, &TG.to_string()).await,
        Some(other)
    );
    assert!(alive(services, &mini).await);
    assert!(alive(services, &cabinet).await);

    let (_, from, closed) = saved(
        ops.set_telegram(client, &TG.to_string(), Some(other), admin)
            .await
            .unwrap(),
    );
    assert_eq!((from, closed), (Some(other), None));
    assert_eq!(
        owner_of(services, IdentityKind::Telegram, &TG.to_string()).await,
        Some(client)
    );
    assert!(exists(services, other).await);
    assert!(!alive(services, &mini).await);
    assert!(!alive(services, &cabinet).await);
    let moved = audit(services, TELEGRAM_MOVED_AUDIT, other).await;
    assert_eq!(moved.len(), 1);
    assert_eq!(moved[0].0["to_client"], client.0);
    let set = audit(services, TELEGRAM_SET_AUDIT, client).await;
    assert_eq!(set[0].0["from_client"], other.0);
    assert_eq!(set[0].0["username"], "morozov_a");
    let gone = notices(services, TEMPLATE_TELEGRAM_REMOVED, other).await;
    assert_eq!(gone.len(), 1);
    assert_eq!(gone[0]["account"], "@morozov_a");
    assert_eq!(
        notices(services, TEMPLATE_TELEGRAM_SET, client).await.len(),
        1
    );
    assert_eq!(
        scalar(
            services,
            "SELECT count(*) FROM client_bots WHERE client_id = $1",
            client.0
        )
        .await,
        1
    );
    assert_eq!(
        scalar(
            services,
            "SELECT count(*) FROM client_bots WHERE client_id = $1",
            other.0
        )
        .await,
        0
    );
    assert_eq!(
        scalar(
            services,
            "SELECT count(*) FROM clients WHERE id = $1 AND bot_unreachable AND bot_unreachable_by = 777001",
            client.0
        )
        .await,
        1
    );
    assert_eq!(
        scalar(
            services,
            "SELECT count(*) FROM clients WHERE id = $1 AND NOT bot_unreachable AND bot_unreachable_by IS NULL",
            other.0
        )
        .await,
        1
    );
    assert_eq!(
        scalar(
            services,
            "SELECT count(*) FROM bot_dialogs WHERE chat_id = $1",
            TG
        )
        .await,
        0
    );
    let (entered, created) = services
        .clients()
        .ensure_telegram(&profile(TG), RegistrationSource::Miniapp, None)
        .await
        .unwrap();
    assert_eq!((entered.id, created), (client, false));
    env.db.cleanup().await;
}

#[tokio::test]
async fn пустой_аккаунт_закрывается_при_переносе_telegram() {
    let Some(env) = env().await else { return };
    let services = &env.services;
    let admin_id = owner(services).await;
    let admin = Actor::Admin(admin_id);
    let ops = services.clients();
    let empty = bot_client(services, TG).await;
    used(
        services,
        "INSERT INTO client_bots (client_id, bot_id, unreachable) VALUES ($1, 777001, false)",
        empty,
    )
    .await;
    let client = site_client(services, &[email("alexey@mail.example")]).await;
    let TelegramSet::Taken { owner } = ops
        .set_telegram(client, &TG.to_string(), None, admin)
        .await
        .unwrap()
    else {
        panic!("ожидался отказ с владельцем")
    };
    assert!(owner.closes);
    let (_, from, closed) = saved(
        ops.set_telegram(client, &TG.to_string(), Some(empty), admin)
            .await
            .unwrap(),
    );
    assert_eq!((from, closed), (Some(empty), Some(empty)));
    assert!(!exists(services, empty).await);
    let merged = audit(services, "client.merged_into", empty).await;
    assert_eq!(merged.len(), 1);
    assert_eq!(merged[0].0["into"], client.0);
    assert_eq!(merged[0].1, Some(admin_id.0));
    assert!(
        audit(services, TELEGRAM_MOVED_AUDIT, empty)
            .await
            .is_empty()
    );
    assert_eq!(
        audit(services, TELEGRAM_SET_AUDIT, client).await[0].0["closed_client"],
        empty.0
    );
    assert_eq!(
        scalar(
            services,
            "SELECT count(*) FROM client_bots WHERE client_id = $1",
            client.0
        )
        .await,
        1
    );
    env.db.cleanup().await;
}

async fn mailed_code(services: &Services, client: ClientId, code: &str) {
    let mut conn = services.store().conn().await.unwrap();
    sqlx::query(
        "WITH rule AS (INSERT INTO auto_broadcasts (trigger, amount, channel, text) \
             VALUES ('lapsed', 30, 'bot', 'Скидка') RETURNING id), \
         batch AS (INSERT INTO broadcasts (text, audience, status, rule_id, rule_day, rule_version, rule_locale) \
             SELECT 'Скидка', '{}', 'done', id, current_date, 1, 'ru' FROM rule RETURNING id), \
         code AS (INSERT INTO promo_codes (code, kind, percent, owner_client_id, valid_until) \
             VALUES ($2, 'percent', 20, $1, now() + interval '5 days') RETURNING id) \
         INSERT INTO auto_broadcast_codes (broadcast_id, client_id, rule_id, percent, days, state, promo_id, issued_at) \
         SELECT batch.id, $1, rule.id, 20, 7, 'issued', code.id, now() FROM rule, batch, code",
    )
    .bind(client.0)
    .bind(code)
    .execute(conn.conn())
    .await
    .unwrap();
}

async fn code_owner(services: &Services, code: &str) -> (i64, bool, String) {
    let mut conn = services.store().conn().await.unwrap();
    sqlx::query_as(
        "SELECT p.owner_client_id, p.active, k.state FROM promo_codes p \
         JOIN auto_broadcast_codes k ON k.promo_id = p.id AND k.client_id = p.owner_client_id WHERE p.code = $1",
    )
    .bind(code)
    .fetch_one(conn.conn())
    .await
    .unwrap()
}

#[tokio::test]
async fn промокод_из_рассылки_переходит_на_основной_аккаунт() {
    let Some(env) = env().await else { return };
    let services = &env.services;
    let admin = Actor::Admin(owner(services).await);
    let ops = services.clients();
    let empty = bot_client(services, TG).await;
    mailed_code(services, empty, "SALE-BOT").await;
    let client = site_client(services, &[email("alexey@mail.example")]).await;
    saved(
        ops.set_telegram(client, &TG.to_string(), Some(empty), admin)
            .await
            .unwrap(),
    );
    assert!(!exists(services, empty).await);
    assert_eq!(
        code_owner(services, "SALE-BOT").await,
        (client.0, true, "sent".to_string())
    );

    let second = bot_client(services, TG + 1).await;
    mailed_code(services, second, "SALE-SECOND").await;
    let shopper = site_client(services, &[email("olga@mail.example")]).await;
    mailed_code(services, shopper, "SALE-SITE").await;
    saved(
        ops.set_telegram(shopper, &(TG + 1).to_string(), Some(second), admin)
            .await
            .unwrap(),
    );
    assert!(!exists(services, second).await);
    assert!(code_owner(services, "SALE-SITE").await.1);
    assert_eq!(
        code_owner(services, "SALE-SECOND").await,
        (shopper.0, false, "sent".to_string())
    );
    env.db.cleanup().await;
}

async fn discounts(services: &Services, client: ClientId) -> Vec<(i16, String, bool)> {
    let mut conn = services.store().conn().await.unwrap();
    sqlx::query_as(
        "SELECT percent, source, revoked_at IS NULL FROM client_discounts WHERE client_id = $1 ORDER BY percent",
    )
    .bind(client.0)
    .fetch_all(conn.conn())
    .await
    .unwrap()
}

#[tokio::test]
async fn личные_скидки_переходят_на_основной_аккаунт() {
    let Some(env) = env().await else { return };
    let services = &env.services;
    let admin = Actor::Admin(owner(services).await);
    let ops = services.clients();
    let empty = bot_client(services, TG).await;
    used(
        services,
        "INSERT INTO client_discounts (client_id, percent, once, source) \
         VALUES ($1, 10, false, 'admin'), ($1, 20, true, 'auto')",
        empty,
    )
    .await;
    let client = site_client(services, &[email("alexey@mail.example")]).await;
    saved(
        ops.set_telegram(client, &TG.to_string(), Some(empty), admin)
            .await
            .unwrap(),
    );
    assert!(!exists(services, empty).await);
    assert_eq!(
        discounts(services, client).await,
        [
            (10, "admin".to_string(), true),
            (20, "auto".to_string(), true)
        ]
    );

    let second = bot_client(services, TG + 1).await;
    used(
        services,
        "INSERT INTO client_discounts (client_id, percent, once, source) \
         VALUES ($1, 15, true, 'admin'), ($1, 30, true, 'auto')",
        second,
    )
    .await;
    let shopper = site_client(services, &[email("olga@mail.example")]).await;
    used(
        services,
        "INSERT INTO client_discounts (client_id, percent, once, source) VALUES ($1, 25, true, 'auto')",
        shopper,
    )
    .await;
    saved(
        ops.set_telegram(shopper, &(TG + 1).to_string(), Some(second), admin)
            .await
            .unwrap(),
    );
    assert!(!exists(services, second).await);
    assert_eq!(
        discounts(services, shopper).await,
        [
            (15, "admin".to_string(), true),
            (25, "auto".to_string(), true),
            (30, "auto".to_string(), false)
        ]
    );
    env.db.cleanup().await;
}

#[tokio::test]
async fn согласие_с_документами_переходит_на_основной_аккаунт() {
    let Some(env) = env().await else { return };
    let services = &env.services;
    let admin = Actor::Admin(owner(services).await);
    let empty = bot_client(services, TG).await;
    used(
        services,
        "INSERT INTO client_consents (client_id, version, channel) \
         VALUES ($1, 'v1', 'miniapp'), ($1, 'v2', 'miniapp')",
        empty,
    )
    .await;
    let client = site_client(services, &[email("alexey@mail.example")]).await;
    used(
        services,
        "INSERT INTO client_consents (client_id, version, channel) VALUES ($1, 'v2', 'site')",
        client,
    )
    .await;
    saved(
        services
            .clients()
            .set_telegram(client, &TG.to_string(), Some(empty), admin)
            .await
            .unwrap(),
    );
    assert!(!exists(services, empty).await);
    let mut conn = services.store().conn().await.unwrap();
    let kept: Vec<(String, String)> = sqlx::query_as(
        "SELECT version, channel FROM client_consents WHERE client_id = $1 ORDER BY version",
    )
    .bind(client.0)
    .fetch_all(conn.conn())
    .await
    .unwrap();
    assert_eq!(
        kept,
        [
            ("v1".to_string(), "miniapp".to_string()),
            ("v2".to_string(), "site".to_string())
        ]
    );
    drop(conn);
    env.db.cleanup().await;
}

#[tokio::test]
async fn почта_переносится_с_другого_аккаунта_вместе_с_паролем() {
    let Some(env) = env().await else { return };
    let services = &env.services;
    let admin = Actor::Admin(owner(services).await);
    let ops = services.clients();
    let source = bot_client(services, TG).await;
    {
        let mut conn = services.store().conn().await.unwrap();
        conn.clients()
            .add_identity(source, &email("olga@mail.example"))
            .await
            .unwrap();
    }
    used(
        services,
        "INSERT INTO client_passwords (client_id, password_hash) VALUES ($1, 'hash-of-olga')",
        source,
    )
    .await;
    used(
        services,
        "INSERT INTO client_balances (client_id, wallet, currency, amount_minor) VALUES ($1, 'main', 'RUB', 100)",
        source,
    )
    .await;
    let source_cabinet = session(services, source, SessionChannel::Cabinet).await;
    let source_mini = session(services, source, SessionChannel::Miniapp).await;
    let target = bot_client(services, TG + 1).await;

    let EmailSet::Taken { owner } = ops
        .set_email(target, " Olga@Mail.example ", None, admin)
        .await
        .unwrap()
    else {
        panic!("ожидался отказ с владельцем")
    };
    assert_eq!(owner.client_id, source);
    assert_eq!(owner.other_logins, vec![IdentityKind::Telegram]);
    assert!(!owner.closes);

    let result = ops
        .set_email(target, "olga@mail.example", Some(source), admin)
        .await
        .unwrap();
    let EmailSet::Saved {
        from_client,
        closed_client,
        password_moved,
        ..
    } = result
    else {
        panic!("ожидался перенос")
    };
    assert_eq!(
        (from_client, closed_client, password_moved),
        (Some(source), None, true)
    );
    assert_eq!(
        owner_of(services, IdentityKind::Email, "olga@mail.example").await,
        Some(target)
    );
    assert!(services.auth().has_password(target).await.unwrap());
    assert!(!services.auth().has_password(source).await.unwrap());
    assert!(!alive(services, &source_cabinet).await);
    assert!(alive(services, &source_mini).await);
    let moved = audit(services, EMAIL_MOVED_AUDIT, source).await;
    assert_eq!(moved.len(), 1);
    assert_eq!(moved[0].0["to_client"], target.0);
    assert_eq!(notices(services, "email_removed", source).await.len(), 1);
    assert_eq!(notices(services, "email_set", target).await.len(), 1);
    let set = audit(services, "client.email_set", target).await;
    assert_eq!(set[0].0["from_client"], source.0);
    assert_eq!(set[0].0["password_moved"], true);

    let lonely = site_client(services, &[email("vera@mail.example")]).await;
    used(
        services,
        "INSERT INTO client_passwords (client_id, password_hash) VALUES ($1, 'hash-of-vera')",
        lonely,
    )
    .await;
    let EmailSet::Taken { owner } = ops
        .set_email(target, "vera@mail.example", None, admin)
        .await
        .unwrap()
    else {
        panic!("ожидался отказ с владельцем")
    };
    assert!(owner.closes);
    assert!(owner.other_logins.is_empty());
    let EmailSet::Saved {
        closed_client,
        password_moved,
        previous,
        ..
    } = ops
        .set_email(target, "vera@mail.example", Some(lonely), admin)
        .await
        .unwrap()
    else {
        panic!("ожидался перенос")
    };
    assert_eq!(closed_client, Some(lonely));
    assert!(!password_moved);
    assert_eq!(previous.as_deref(), Some("olga@mail.example"));
    assert!(!exists(services, lonely).await);
    assert_eq!(
        owner_of(services, IdentityKind::Email, "olga@mail.example").await,
        None
    );
    env.db.cleanup().await;
}
