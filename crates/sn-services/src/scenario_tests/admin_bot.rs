use super::*;
use crate::admin_bot::{
    ALREADY_LINKED, AdminBotPrompt, AdminBotUpdate, EXPIRED, LINK_TTL_MINUTES, OFF, TAKEN,
    UNAVAILABLE,
};
use crate::admin_link::LinkConfirm;
use crate::admins::NewAdminRequest;
use sn_domain::access::{AdminPrincipal, AdminRole, Permission};

const TELEGRAM: i64 = 7_100;

async fn bot_env() -> Option<(Env, AdminId)> {
    let env = env_with_fallbacks(
        ModuleRegistry::catalog_only(),
        EnvFallbacks {
            bot_token: Some(["123456", "TEST-secret-token"].join(":")),
            ..EnvFallbacks::default()
        },
    )
    .await?;
    set_bot(&env.services).await;
    let owner = owner(&env.services).await;
    Some((env, owner))
}

async fn switch(services: &Services, by: AdminId, enabled: bool) {
    let saved = services
        .admin_bot()
        .update(&AdminBotUpdate { enabled }, by)
        .await
        .unwrap();
    assert_eq!(saved.enabled, enabled);
}

async fn colleague(
    services: &Services,
    owner: AdminId,
    email: &str,
    role: AdminRole,
    permissions: &[Permission],
) -> AdminId {
    let issued = services
        .admins()
        .create(
            owner,
            &NewAdminRequest {
                email: email.into(),
                role,
                permissions: permissions.to_vec(),
                utm_links: None,
                utm_sums: false,
                utm_sources: None,
                module_pages: None,
            },
        )
        .await
        .unwrap();
    services
        .auth()
        .change_admin_password(
            issued.admin.id,
            &issued.password,
            PASSWORD,
            &RequestMeta::default(),
        )
        .await
        .unwrap();
    issued.admin.id
}

async fn login(services: &Services, email: &str) -> AdminPrincipal {
    services
        .auth()
        .admin_login(email, PASSWORD, None, &RequestMeta::default())
        .await
        .unwrap()
        .principal
}

fn confirm() -> LinkConfirm {
    LinkConfirm {
        password: PASSWORD.into(),
        code: None,
    }
}

async fn issue(services: &Services, actor: &AdminPrincipal) -> String {
    let start = services.admin_bot().start(actor, &confirm()).await.unwrap();
    let (bot, param) = start.link.rsplit_once("?start=").unwrap();
    assert_eq!(bot, "https://t.me/stealth_vpn_bot");
    assert!(param.len() <= 64);
    param.to_string()
}

async fn link(services: &Services, actor: &AdminPrincipal, telegram: i64) {
    let code = issue(services, actor).await;
    services
        .admin_bot()
        .confirm(&code, &profile(telegram))
        .await
        .unwrap();
}

async fn allowed(services: &Services, telegram: i64) -> bool {
    services
        .admin_bot()
        .principal(telegram)
        .await
        .unwrap()
        .is_some()
}

async fn journal(services: &Services) -> Vec<String> {
    let mut conn = services.store().conn().await.unwrap();
    sqlx::query_scalar(
        "SELECT action FROM audit_log WHERE action IN \
         ('admin.bot_linked', 'admin.bot_unlinked', 'settings.bot_admin') ORDER BY id",
    )
    .fetch_all(conn.conn())
    .await
    .unwrap()
}

#[tokio::test]
async fn по_умолчанию_админка_в_боте_закрыта() {
    let Some((env, owner)) = bot_env().await else {
        return;
    };
    let services = &env.services;
    let ops = services.admin_bot();
    let actor = login(services, "owner@example.com").await;
    let state = ops.state(owner).await.unwrap();
    assert!(!state.enabled);
    assert_eq!(state.linked, None);
    assert_eq!(code(ops.start(&actor, &confirm()).await), OFF);
    let client = telegram_client(services, TELEGRAM).await;
    assert!(!ops.shown_to(client).await.unwrap());
    assert!(!allowed(services, TELEGRAM).await);
    switch(services, owner, true).await;
    link(services, &actor, TELEGRAM).await;
    assert!(allowed(services, TELEGRAM).await);
    assert!(ops.shown_to(client).await.unwrap());
    switch(services, owner, false).await;
    assert!(!allowed(services, TELEGRAM).await);
    assert!(!ops.shown_to(client).await.unwrap());
    assert!(ops.state(owner).await.unwrap().linked.is_some());
    switch(services, owner, true).await;
    assert!(allowed(services, TELEGRAM).await);
    assert_eq!(
        journal(services).await,
        [
            "settings.bot_admin",
            "admin.bot_linked",
            "settings.bot_admin",
            "settings.bot_admin"
        ]
    );
    env.db.cleanup().await;
}

#[tokio::test]
async fn ссылка_срабатывает_один_раз_и_живёт_недолго() {
    let Some((env, owner)) = bot_env().await else {
        return;
    };
    let services = &env.services;
    let ops = services.admin_bot();
    switch(services, owner, true).await;
    let actor = login(services, "owner@example.com").await;
    assert_eq!(
        code(
            ops.start(
                &actor,
                &LinkConfirm {
                    password: "чужой-пароль-123".into(),
                    code: None,
                },
            )
            .await
        ),
        "auth.wrong_password"
    );
    let first = issue(services, &actor).await;
    let second = issue(services, &actor).await;
    let user = profile(TELEGRAM);
    assert_eq!(code(ops.confirm(&first, &user).await), EXPIRED);
    match ops.prompt(&second, &user).await.unwrap() {
        AdminBotPrompt::Ask { account, .. } => assert_eq!(account, "o***@example.com"),
        other => panic!("{other:?}"),
    }
    ops.confirm(&second, &user).await.unwrap();
    assert_eq!(code(ops.confirm(&second, &user).await), EXPIRED);
    assert_eq!(
        code(ops.confirm(&second, &profile(TELEGRAM + 1)).await),
        EXPIRED
    );
    assert_eq!(code(ops.start(&actor, &confirm()).await), ALREADY_LINKED);
    ops.unlink(owner).await.unwrap();
    assert!(!allowed(services, TELEGRAM).await);

    let late = issue(services, &actor).await;
    env.clock
        .set(start() + Duration::minutes(LINK_TTL_MINUTES) + Duration::seconds(1));
    assert_eq!(code(ops.prompt(&late, &user).await), EXPIRED);
    assert_eq!(code(ops.confirm(&late, &user).await), EXPIRED);

    let refused = issue(services, &actor).await;
    ops.reject(&refused).await.unwrap();
    assert_eq!(code(ops.confirm(&refused, &user).await), EXPIRED);

    let closed = issue(services, &actor).await;
    switch(services, owner, false).await;
    assert_eq!(code(ops.confirm(&closed, &user).await), EXPIRED);
    switch(services, owner, true).await;

    for wrong in ["", "admlink_", "admlink_zz", "tglink_0123456789abcdef"] {
        assert_eq!(code(ops.confirm(wrong, &user).await), EXPIRED);
    }
    assert!(!allowed(services, TELEGRAM).await);
    env.db.cleanup().await;
}

#[tokio::test]
async fn ссылка_гаснет_вместе_с_сессией_админки() {
    let Some((env, owner)) = bot_env().await else {
        return;
    };
    let services = &env.services;
    switch(services, owner, true).await;
    let actor = login(services, "owner@example.com").await;
    let code_of = issue(services, &actor).await;
    let mut conn = services.store().conn().await.unwrap();
    sqlx::query("UPDATE admin_sessions SET revoked_at = now() WHERE id = $1")
        .bind(actor.session_id)
        .execute(conn.conn())
        .await
        .unwrap();
    drop(conn);
    assert_eq!(
        code(
            services
                .admin_bot()
                .confirm(&code_of, &profile(TELEGRAM))
                .await
        ),
        EXPIRED
    );
    env.db.cleanup().await;
}

#[tokio::test]
async fn один_telegram_не_достаётся_двум_администраторам() {
    let Some((env, owner)) = bot_env().await else {
        return;
    };
    let services = &env.services;
    let ops = services.admin_bot();
    switch(services, owner, true).await;
    let helper = colleague(services, owner, "olga@example.com", AdminRole::Support, &[]).await;
    let first = login(services, "owner@example.com").await;
    let second = login(services, "olga@example.com").await;
    link(services, &first, TELEGRAM).await;
    let param = issue(services, &second).await;
    let user = profile(TELEGRAM);
    assert_eq!(code(ops.prompt(&param, &user).await), TAKEN);
    assert_eq!(code(ops.confirm(&param, &user).await), TAKEN);
    let holder = ops.principal(TELEGRAM).await.unwrap().unwrap();
    assert_eq!(holder.admin_id, owner);
    assert_eq!(ops.state(helper).await.unwrap().linked, None);
    ops.confirm(&param, &profile(TELEGRAM + 1)).await.unwrap();
    let other = ops.principal(TELEGRAM + 1).await.unwrap().unwrap();
    assert_eq!((other.admin_id, other.role), (helper, AdminRole::Support));
    env.db.cleanup().await;
}

#[tokio::test]
async fn указанный_в_карточке_telegram_доступа_не_даёт() {
    let Some((env, owner)) = bot_env().await else {
        return;
    };
    let services = &env.services;
    switch(services, owner, true).await;
    let mut conn = services.store().conn().await.unwrap();
    sqlx::query("UPDATE admins SET telegram_ids = ARRAY[$1::bigint] WHERE id = $2")
        .bind(TELEGRAM)
        .bind(owner.0)
        .execute(conn.conn())
        .await
        .unwrap();
    drop(conn);
    let client = telegram_client(services, TELEGRAM).await;
    assert!(!allowed(services, TELEGRAM).await);
    assert!(!services.admin_bot().shown_to(client).await.unwrap());
    env.db.cleanup().await;
}

#[tokio::test]
async fn отключение_и_сбросы_отвязывают_telegram() {
    let Some((env, owner)) = bot_env().await else {
        return;
    };
    let services = &env.services;
    switch(services, owner, true).await;
    let client = telegram_client(services, TELEGRAM).await;
    let id = colleague(services, owner, "olga@example.com", AdminRole::Admin, &[]).await;
    let ops = services.admins();

    link(
        services,
        &login(services, "olga@example.com").await,
        TELEGRAM,
    )
    .await;
    assert!(allowed(services, TELEGRAM).await);
    ops.disable(owner, id).await.unwrap();
    assert!(!allowed(services, TELEGRAM).await);
    assert!(!services.admin_bot().shown_to(client).await.unwrap());
    ops.enable(owner, id).await.unwrap();
    assert!(!allowed(services, TELEGRAM).await);

    link(
        services,
        &login(services, "olga@example.com").await,
        TELEGRAM,
    )
    .await;
    let issued = ops.reset_password(owner, id).await.unwrap();
    assert!(!allowed(services, TELEGRAM).await);
    services
        .auth()
        .change_admin_password(id, &issued.password, PASSWORD, &RequestMeta::default())
        .await
        .unwrap();

    link(
        services,
        &login(services, "olga@example.com").await,
        TELEGRAM,
    )
    .await;
    let changed = "другой-надёжный-пароль";
    services
        .auth()
        .change_admin_password(id, PASSWORD, changed, &RequestMeta::default())
        .await
        .unwrap();
    assert!(allowed(services, TELEGRAM).await);

    let mut conn = services.store().conn().await.unwrap();
    sqlx::query("UPDATE admins SET disabled_at = now() WHERE id = $1")
        .bind(id.0)
        .execute(conn.conn())
        .await
        .unwrap();
    drop(conn);
    assert!(!allowed(services, TELEGRAM).await);
    assert!(!services.admin_bot().shown_to(client).await.unwrap());
    env.db.cleanup().await;
}

#[tokio::test]
async fn права_в_боте_берутся_в_момент_нажатия() {
    let Some((env, owner)) = bot_env().await else {
        return;
    };
    let services = &env.services;
    switch(services, owner, true).await;
    let id = colleague(services, owner, "olga@example.com", AdminRole::Admin, &[]).await;
    link(
        services,
        &login(services, "olga@example.com").await,
        TELEGRAM,
    )
    .await;
    let bot = services.admin_bot();
    for (role, money, clients) in [
        (AdminRole::Owner, true, true),
        (AdminRole::Admin, true, true),
        (AdminRole::Support, false, true),
        (AdminRole::ReadOnly, false, true),
        (AdminRole::Custom, false, false),
    ] {
        let mut conn = services.store().conn().await.unwrap();
        conn.admins().set_role(id, role, &[]).await.unwrap();
        drop(conn);
        let principal = bot.principal(TELEGRAM).await.unwrap().unwrap();
        let mut expected = login(services, "olga@example.com").await;
        expected.session_id = 0;
        assert_eq!(principal, expected);
        assert_eq!(principal.can(Permission::Money), money, "{role:?}");
        assert_eq!(principal.can(Permission::ClientsRead), clients, "{role:?}");
        match bot.summary(&principal).await {
            Ok(summary) => {
                assert!(clients, "{role:?}");
                assert_eq!(summary.money.is_some(), money, "{role:?}");
                assert_eq!(
                    summary.support_waiting.is_some(),
                    principal.can(Permission::Support),
                    "{role:?}"
                );
            }
            Err(err) => {
                assert!(!clients, "{role:?}: {err}");
                assert!(matches!(err, ServiceError::Forbidden));
            }
        }
    }
    env.db.cleanup().await;
}

#[tokio::test]
async fn без_бота_ссылку_не_выдать() {
    let Some(env) = env().await else { return };
    let services = &env.services;
    let owner = owner(services).await;
    switch(services, owner, true).await;
    let actor = login(services, "owner@example.com").await;
    assert_eq!(services.admin_bot().state(owner).await.unwrap().bot, None);
    assert_eq!(
        code(services.admin_bot().start(&actor, &confirm()).await),
        UNAVAILABLE
    );
    env.db.cleanup().await;
}
