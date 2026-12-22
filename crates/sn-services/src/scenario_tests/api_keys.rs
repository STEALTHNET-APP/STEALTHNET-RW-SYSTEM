use super::*;
use crate::admins::NewAdminRequest;
use crate::api_keys::{NewKeyRequest, TOKEN_PREFIX};
use sn_domain::access::{AdminPrincipal, AdminRole, Permission};

fn session(admin_id: AdminId, role: AdminRole) -> AdminPrincipal {
    AdminPrincipal {
        admin_id,
        role,
        permissions: Vec::new(),
        session_id: 1,
        api_key: None,
        utm_links: None,
        utm_sums: false,
        utm_sources: None,
        module_pages: Default::default(),
    }
}

fn request(name: &str, permissions: &[Permission], days: Option<i64>) -> NewKeyRequest {
    NewKeyRequest {
        name: name.into(),
        permissions: permissions.to_vec(),
        expires_in_days: days,
        password: PASSWORD.into(),
        code: None,
    }
}

async fn member(
    services: &Services,
    owner: AdminId,
    email: &str,
    role: AdminRole,
) -> (AdminId, String) {
    let issued = services
        .admins()
        .create(
            owner,
            &NewAdminRequest {
                email: email.into(),
                role,
                permissions: Vec::new(),
                utm_links: None,
                utm_sums: false,
                utm_sources: None,
                module_pages: None,
            },
        )
        .await
        .unwrap();
    (issued.admin.id, issued.password)
}

#[tokio::test]
async fn ключ_api_действует_в_пределах_прав_создателя() {
    let Some(env) = env().await else { return };
    let services = &env.services;
    let owner = owner(services).await;
    let keys = services.api_keys();
    let by_owner = session(owner, AdminRole::Owner);
    for (bad, expected) in [
        (
            request("  ", &[Permission::ClientsRead], None),
            "api_keys.name",
        ),
        (request("Выгрузка", &[], None), "api_keys.permissions"),
        (
            request("Выгрузка", &[Permission::Admins], None),
            "api_keys.permissions",
        ),
        (
            request("Выгрузка", &[Permission::ClientsRead], Some(0)),
            "api_keys.expiry",
        ),
    ] {
        assert_eq!(code(keys.create(&by_owner, &bad).await), expected);
    }
    let (support, _) = member(services, owner, "support@example.com", AdminRole::Support).await;
    assert_eq!(
        code(
            keys.create(
                &session(support, AdminRole::Support),
                &request("Деньги", &[Permission::Money], None)
            )
            .await
        ),
        "api_keys.permissions"
    );
    let (admin, admin_password) =
        member(services, owner, "admin@example.com", AdminRole::Admin).await;
    let issued = keys
        .create(
            &session(admin, AdminRole::Admin),
            &NewKeyRequest {
                password: admin_password,
                ..request(
                    "Выгрузка",
                    &[
                        Permission::ClientsRead,
                        Permission::Money,
                        Permission::ClientsRead,
                    ],
                    Some(30),
                )
            },
        )
        .await
        .unwrap();
    assert!(issued.token.starts_with(TOKEN_PREFIX));
    assert_eq!(issued.key.prefix, issued.token[..12]);
    assert_eq!(
        issued.key.permissions,
        [Permission::ClientsRead, Permission::Money]
    );
    let principal = keys.principal(&issued.token).await.unwrap();
    assert_eq!(principal.api_key, Some(issued.key.id));
    assert_eq!(principal.admin_id, admin);
    assert!(principal.can(Permission::ClientsRead));
    assert!(principal.can(Permission::Money));
    assert!(!principal.can(Permission::ClientsWrite));
    assert!(!principal.can(Permission::Settings));
    assert_eq!(
        code(
            keys.create(
                &principal,
                &request("Ещё", &[Permission::ClientsRead], None)
            )
            .await
        ),
        "auth.forbidden"
    );
    services
        .admins()
        .set_role(owner, admin, AdminRole::Support)
        .await
        .unwrap();
    let demoted = keys.principal(&issued.token).await.unwrap();
    assert!(demoted.can(Permission::ClientsRead));
    assert!(!demoted.can(Permission::Money));
    services.admins().disable(owner, admin).await.unwrap();
    assert!(keys.principal(&issued.token).await.is_err());
    services.admins().enable(owner, admin).await.unwrap();
    assert!(keys.principal(&issued.token).await.is_ok());
    env.clock.set(start() + Duration::days(31));
    assert!(keys.principal(&issued.token).await.is_err());
    assert!(keys.list().await.unwrap()[0].expired);
    env.clock.set(start());
    let revoked = keys.revoke(&by_owner, issued.key.id).await.unwrap();
    assert!(revoked.revoked);
    assert!(keys.principal(&issued.token).await.is_err());
    assert!(keys.principal("snk_не_ключ").await.is_err());
    env.db.cleanup().await;
}

#[tokio::test]
async fn ключу_api_не_выдаются_вход_за_клиента_и_синхронизация() {
    let Some(env) = env().await else { return };
    let services = &env.services;
    let owner = owner(services).await;
    let keys = services.api_keys();
    let by_owner = session(owner, AdminRole::Owner);
    for permission in [Permission::ClientsLogin, Permission::RemnaSync] {
        assert_eq!(
            code(
                keys.create(
                    &by_owner,
                    &request("Интеграция", &[Permission::ClientsRead, permission], None)
                )
                .await
            ),
            "api_keys.permissions",
            "{permission:?}"
        );
    }
    let token = crate::api_keys::new_token();
    {
        let mut conn = services.store().conn().await.unwrap();
        conn.api_keys()
            .create(&sn_store::NewApiKey {
                name: "Старый ключ".into(),
                token_prefix: token[..12].to_string(),
                token_hash: crate::auth::token_hash(&token),
                permissions: vec![
                    Permission::ClientsRead,
                    Permission::ClientsLogin,
                    Permission::RemnaSync,
                ],
                created_by: owner,
                expires_at: None,
            })
            .await
            .unwrap();
    }
    let principal = keys.principal(&token).await.unwrap();
    assert!(principal.can(Permission::ClientsRead));
    assert!(!principal.can(Permission::ClientsLogin));
    assert!(!principal.can(Permission::RemnaSync));
    env.db.cleanup().await;
}

#[tokio::test]
async fn ключ_api_выпускается_только_с_паролем_и_гаснет_при_сбросе_пароля_и_2fa() {
    let Some(env) = env().await else { return };
    let services = &env.services;
    let owner = owner(services).await;
    let keys = services.api_keys();
    let by_owner = session(owner, AdminRole::Owner);
    for password in ["", "не-тот-пароль-1"] {
        assert_eq!(
            code(
                keys.create(
                    &by_owner,
                    &NewKeyRequest {
                        password: password.into(),
                        ..request("Выгрузка", &[Permission::ClientsRead], None)
                    }
                )
                .await
            ),
            "auth.wrong_password"
        );
    }
    let (admin, admin_password) =
        member(services, owner, "keys@example.com", AdminRole::Admin).await;
    let personal = keys
        .create(
            &session(admin, AdminRole::Admin),
            &NewKeyRequest {
                password: admin_password,
                ..request("Скрипт", &[Permission::ClientsRead], None)
            },
        )
        .await
        .unwrap();
    assert!(keys.principal(&personal.token).await.is_ok());
    services
        .admins()
        .reset_password(owner, admin)
        .await
        .unwrap();
    assert!(
        keys.principal(&personal.token).await.is_err(),
        "после сброса пароля ключи админа отозваны"
    );
    let own = keys
        .create(
            &by_owner,
            &request("Свой", &[Permission::ClientsRead], None),
        )
        .await
        .unwrap();
    assert!(keys.principal(&own.token).await.is_ok());
    env.db.cleanup().await;
}

#[tokio::test]
async fn истёкший_ключ_убирают_из_списка_без_отзыва() {
    let Some(env) = env().await else { return };
    let services = &env.services;
    let owner = session(owner(services).await, AdminRole::Owner);
    let keys = services.api_keys();
    let issued = keys
        .create(
            &owner,
            &request("Выгрузка", &[Permission::ClientsRead], Some(30)),
        )
        .await
        .unwrap();
    assert_eq!(
        code(keys.hide(&owner, issued.key.id).await),
        "api_keys.active"
    );
    env.clock.set(start() + Duration::days(31));
    keys.hide(&owner, issued.key.id).await.unwrap();
    assert_eq!(keys.list().await.unwrap(), []);
    env.clock.set(start());
    assert!(keys.principal(&issued.token).await.is_err());
    env.db.cleanup().await;
}
