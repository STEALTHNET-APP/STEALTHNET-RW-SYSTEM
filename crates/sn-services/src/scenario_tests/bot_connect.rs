use super::*;
use crate::bot_connect::{ConnectPage, EXPIRED};
use crate::connect_apps::ConnectAppsUpdate;
use sn_domain::connect::{ConnectApp, ConnectApps, LinkButton, Platform, Step, Text};
use sn_domain::ids::{RemnaUserId, SubscriptionId};
use sn_domain::settings::ConnectUpdate;
use sn_domain::subscription::{AutoRenewState, RemnaLink, SubscriptionKind};
use sn_remnawave::fake::{Fault, sample_user};
use sn_store::NewSubscription;

async fn subscription(env: &Env, client: ClientId, remna: i64) -> SubscriptionId {
    let user = sample_user(remna, &format!("sn_{remna}"));
    env.remna.insert_user(user.clone());
    let mut conn = env.services.store().conn().await.unwrap();
    let id = conn
        .subscriptions()
        .create(&NewSubscription {
            client_id: client,
            tariff_id: None,
            kind: SubscriptionKind::Paid,
            extra_devices: 0,
            autorenew: AutoRenewState::default(),
        })
        .await
        .unwrap()
        .id;
    conn.subscriptions()
        .link_remna(
            id,
            &RemnaLink {
                user_id: RemnaUserId(remna),
                username: user.username,
                short_uuid: Some(user.short_uuid),
            },
        )
        .await
        .unwrap();
    id
}

async fn open(env: &Env, key: &str) -> ServiceResult<ConnectPage> {
    env.services.set_remna(Some(env.remna.clone()));
    env.services.bot_connect().open(key).await
}

async fn run(env: &Env, sql: &str, id: i64) {
    let mut conn = env.services.store().conn().await.unwrap();
    sqlx::query(sql)
        .bind(id)
        .execute(conn.conn())
        .await
        .unwrap();
}

#[tokio::test]
async fn ссылку_в_приложение_строит_сервер_по_коду_подписки() {
    let Some(env) = env().await else { return };
    let client = telegram_client(&env.services, 5_093_118_951).await;
    subscription(&env, client, 951).await;
    let page = open(&env, "short951").await.unwrap();
    assert_eq!(page.subscription_url, "https://sub.example.com/short951");
    let happ = &page.apps[&Platform::Ios][0];
    assert_eq!(happ.id, "happ");
    assert!(happ.opens);
    assert_eq!(
        happ.link.as_deref(),
        Some("happ://add/https://sub.example.com/short951")
    );
    assert_eq!(happ.install.len(), 1);
    assert!(!page.apps.contains_key(&Platform::AppleTv));

    env.clock.set(start() + Duration::days(90));
    for key in [
        "short951",
        "https://sub.example.com/short951",
        "https://old.example.net/short951",
        "https://evil.example/api/sub/short951/?to=https://evil.example",
    ] {
        assert_eq!(open(&env, key).await.unwrap(), page, "{key}");
    }
    for key in [
        "",
        "short952",
        "https://evil.example",
        "https://evil.example/install",
        "happ://add/https://evil.example",
        "short951' OR 1=1",
        "%",
    ] {
        assert_eq!(code(open(&env, key).await), EXPIRED, "{key}");
    }
    env.db.cleanup().await;
}

#[tokio::test]
async fn новая_ссылка_удаление_и_блокировка_закрывают_прежнюю() {
    let Some(env) = env().await else { return };
    let client = telegram_client(&env.services, 5_093_118_952).await;
    let id = subscription(&env, client, 952).await;
    env.services.set_remna(Some(env.remna.clone()));
    let fresh = env
        .services
        .subscriptions()
        .reissue_link(id, Actor::Client(client))
        .await
        .unwrap();
    assert_eq!(code(open(&env, "short952").await), EXPIRED);
    assert_eq!(open(&env, &fresh).await.unwrap().subscription_url, fresh);

    let mut user = env.remna.user(RemnaUserId(952)).unwrap();
    let before = user.short_uuid.clone();
    user.short_uuid = "revoked952".into();
    user.subscription_url = "https://sub.example.com/revoked952".into();
    env.remna.insert_user(user);
    assert_eq!(code(open(&env, &before).await), EXPIRED);
    assert_eq!(code(open(&env, &before).await), EXPIRED);
    assert!(open(&env, "revoked952").await.is_ok());

    env.remna.fail_on("get_user", Fault::Unavailable);
    let down = open(&env, "revoked952").await.unwrap_err();
    assert!(matches!(down, ServiceError::Remna(_)), "{down:?}");

    run(
        &env,
        "UPDATE clients SET status = 'blocked' WHERE id = $1",
        client.0,
    )
    .await;
    assert_eq!(code(open(&env, "revoked952").await), EXPIRED);
    run(
        &env,
        "UPDATE clients SET status = 'active' WHERE id = $1",
        client.0,
    )
    .await;
    run(
        &env,
        "UPDATE subscriptions SET ended_at = now() WHERE id = $1",
        id.0,
    )
    .await;
    assert_eq!(code(open(&env, "revoked952").await), EXPIRED);
    run(
        &env,
        "UPDATE subscriptions SET ended_at = NULL WHERE id = $1",
        id.0,
    )
    .await;
    assert!(open(&env, "revoked952").await.is_ok());
    run(&env, "DELETE FROM subscriptions WHERE id = $1", id.0).await;
    assert_eq!(code(open(&env, "revoked952").await), EXPIRED);
    env.db.cleanup().await;
}

#[tokio::test]
async fn показываются_только_включённые_приложения_а_happ_шифруется() {
    let Some(env) = env().await else { return };
    let admin = owner(&env.services).await;
    let client = telegram_client(&env.services, 5_093_118_953).await;
    subscription(&env, client, 953).await;
    let app = |name: &str, link: Option<&str>, enabled: bool| ConnectApp {
        id: String::new(),
        name: name.into(),
        icon: None,
        enabled,
        featured: false,
        steps: vec![
            Step::Install {
                text: Text::default(),
                buttons: vec![LinkButton {
                    label: Text::new("Магазин", "Store"),
                    url: "https://store.example.com/app".into(),
                }],
            },
            Step::Add {
                text: Text::default(),
                link: link.map(str::to_string),
            },
            Step::Connect {
                text: Text::default(),
                buttons: Vec::new(),
            },
        ],
    };
    let list = ConnectApps(
        [(
            Platform::Ios,
            vec![
                app("Happ", Some("happ://add/{url}"), true),
                app("Off", Some("off://add/{url}"), false),
                app("Web", Some("https://web.example.com/add?u={url}"), true),
                app("Plain", None, true),
            ],
        )]
        .into_iter()
        .collect(),
    );
    env.services
        .connect_apps()
        .update(&ConnectAppsUpdate { apps: Some(list) }, admin)
        .await
        .unwrap();
    env.services
        .settings_ops()
        .update_connect(
            &serde_json::from_value::<ConnectUpdate>(serde_json::json!({
                "mode": "ours", "page_config": null, "happ_crypt4": true
            }))
            .unwrap(),
            admin,
        )
        .await
        .unwrap();
    let page = open(&env, "short953").await.unwrap();
    let apps = &page.apps[&Platform::Ios];
    let names: Vec<&str> = apps.iter().map(|a| a.name.as_str()).collect();
    assert_eq!(names, vec!["Happ", "Web", "Plain"]);
    let happ = apps[0].link.as_deref().unwrap();
    assert!(happ.starts_with("happ://crypt4/"), "{happ}");
    assert!(!happ.contains("sub.example.com"), "{happ}");
    assert!(apps[0].opens);
    assert!(!apps[1].opens);
    assert_eq!(
        apps[1].link.as_deref(),
        Some("https://web.example.com/add?u=https://sub.example.com/short953")
    );
    assert_eq!(apps[2].link, None);
    assert!(!apps[2].opens);
    env.db.cleanup().await;
}
