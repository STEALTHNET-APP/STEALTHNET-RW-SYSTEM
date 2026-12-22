use super::app_links::{empty_subscription, subscription};
use super::*;
use crate::device_links::{DeviceLink, DevicePage, EMAIL_EXPIRED, EXPIRED, LinkSource, PageState};
use crate::limits::RATE_LIMITED;
use sn_domain::ids::{RemnaUserId, SubscriptionId};
use sn_domain::subscription::RemnaLink;
use sn_remnawave::RemnawaveApi;
use sn_remnawave::fake::{Fault, sample_user};

fn token(link: &DeviceLink) -> &str {
    link.path.strip_prefix("/open-app#").unwrap()
}

async fn issue(env: &Env, id: SubscriptionId, source: LinkSource) -> DeviceLink {
    env.services.device_links().issue(id, source).await.unwrap()
}

async fn open(env: &Env, link: &DeviceLink) -> ServiceResult<DevicePage> {
    env.services.device_links().open(token(link)).await
}

async fn rows(env: &Env) -> Vec<String> {
    let mut conn = env.services.store().conn().await.unwrap();
    sqlx::query_scalar("SELECT l::text FROM device_links l ORDER BY created_at")
        .fetch_all(conn.conn())
        .await
        .unwrap()
}

#[tokio::test]
async fn ссылка_для_устройства_открывается_много_раз_и_не_хранит_подписку() {
    let Some(env) = env().await else { return };
    let client = telegram_client(&env.services, 5_093_119_001).await;
    let id = subscription(&env, client, 9001).await;
    let link = issue(&env, id, LinkSource::Cabinet).await;
    assert_eq!(token(&link).len(), 65);
    assert!(token(&link).starts_with('d'));
    assert_eq!(link.expires_at, start() + Duration::hours(24));
    assert!(!format!("{link:?}").contains(token(&link)));

    for _ in 0..3 {
        let page = open(&env, &link).await.unwrap();
        assert_eq!(page.state, PageState::Ready);
        assert_eq!(
            page.subscription_url.as_deref(),
            Some("https://sub.example.com/short9001")
        );
        assert_eq!(page.link_expires_at, link.expires_at);
        assert!(!format!("{page:?}").contains("short9001"));
    }
    let stored = rows(&env).await;
    assert_eq!(stored.len(), 1);
    for secret in [token(&link), "sub.example.com", "short9001"] {
        assert!(!stored[0].contains(secret), "{stored:?}");
    }
    let links = env.services.device_links();
    for bad in [
        String::new(),
        "f".repeat(64),
        format!("d{}", "f".repeat(64)),
        token(&link).to_uppercase(),
        token(&link)[..64].to_string(),
    ] {
        assert_eq!(code(links.open(&bad).await), EXPIRED, "{bad}");
    }
    env.db.cleanup().await;
}

#[tokio::test]
async fn срок_зависит_от_того_откуда_ссылка() {
    let Some(env) = env().await else { return };
    let client = telegram_client(&env.services, 5_093_119_002).await;
    let id = subscription(&env, client, 9002).await;
    for source in [
        LinkSource::Cabinet,
        LinkSource::Miniapp,
        LinkSource::Bot,
        LinkSource::Checkout,
    ] {
        let link = issue(&env, id, source).await;
        assert_eq!(link.expires_at, start() + Duration::hours(24), "{source:?}");
    }
    let screen = issue(&env, id, LinkSource::Checkout).await;
    let letter = issue(&env, id, LinkSource::Email).await;
    assert_eq!(letter.expires_at, start() + Duration::days(30));

    env.clock.set(start() + Duration::hours(24));
    assert_eq!(code(open(&env, &screen).await), EXPIRED);
    assert!(open(&env, &letter).await.is_ok());
    env.clock.set(start() + Duration::days(30));
    assert_eq!(code(open(&env, &letter).await), EMAIL_EXPIRED);
    env.clock.set(start() + Duration::days(61));
    issue(&env, id, LinkSource::Bot).await;
    assert_eq!(rows(&env).await.len(), 1);
    assert_eq!(code(open(&env, &letter).await), EXPIRED);
    env.db.cleanup().await;
}

#[tokio::test]
async fn отзыв_гасит_все_ссылки_только_этой_подписки() {
    let Some(env) = env().await else { return };
    let client = telegram_client(&env.services, 5_093_119_003).await;
    let id = subscription(&env, client, 9003).await;
    let other = subscription(&env, client, 9004).await;
    let links = env.services.device_links();
    assert_eq!(links.active_own(id, client).await.unwrap().until, None);
    let mine = issue(&env, id, LinkSource::Cabinet).await;
    let letter = issue(&env, id, LinkSource::Email).await;
    let kept = issue(&env, other, LinkSource::Bot).await;
    assert_eq!(
        links.active_own(id, client).await.unwrap().until,
        Some(letter.expires_at)
    );
    assert_eq!(links.revoke(id).await.unwrap(), 2);
    assert_eq!(links.revoke(id).await.unwrap(), 0);
    assert_eq!(code(open(&env, &mine).await), EXPIRED);
    assert_eq!(code(open(&env, &letter).await), EXPIRED);
    assert!(open(&env, &kept).await.is_ok());
    assert_eq!(links.active_own(id, client).await.unwrap().until, None);
    env.db.cleanup().await;
}

#[tokio::test]
async fn новый_ключ_и_блокировка_гасят_ссылку() {
    let Some(env) = env().await else { return };
    let client = telegram_client(&env.services, 5_093_119_005).await;
    let id = subscription(&env, client, 9005).await;
    let links = env.services.device_links();
    let link = issue(&env, id, LinkSource::Email).await;
    env.services
        .subscriptions()
        .reissue_link(id, Actor::Client(client))
        .await
        .unwrap();
    assert_eq!(code(open(&env, &link).await), EXPIRED);
    assert_eq!(links.active_own(id, client).await.unwrap().until, None);

    let fresh = issue(&env, id, LinkSource::Cabinet).await;
    assert!(open(&env, &fresh).await.is_ok());
    env.remna
        .revoke_user(RemnaUserId(9005), &Default::default())
        .await
        .unwrap();
    assert_eq!(code(open(&env, &fresh).await), EXPIRED);

    let last = issue(&env, id, LinkSource::Cabinet).await;
    let mut conn = env.services.store().conn().await.unwrap();
    sqlx::query("UPDATE clients SET status = 'blocked' WHERE id = $1")
        .bind(client.0)
        .execute(conn.conn())
        .await
        .unwrap();
    drop(conn);
    assert_eq!(code(open(&env, &last).await), EXPIRED);
    assert!(links.issue(id, LinkSource::Bot).await.is_err());
    env.db.cleanup().await;
}

#[tokio::test]
async fn ссылка_ждёт_пока_подписка_готовится() {
    let Some(env) = env().await else { return };
    let client = telegram_client(&env.services, 5_093_119_006).await;
    let id = empty_subscription(&env, client).await;
    let link = issue(&env, id, LinkSource::Checkout).await;
    let page = open(&env, &link).await.unwrap();
    assert_eq!(page.state, PageState::Preparing);
    assert_eq!(page.subscription_url, None);

    let user = sample_user(9006, "sn_9006");
    env.remna.insert_user(user.clone());
    let mut conn = env.services.store().conn().await.unwrap();
    conn.subscriptions()
        .link_remna(
            id,
            &RemnaLink {
                user_id: RemnaUserId(9006),
                username: user.username,
                short_uuid: Some(user.short_uuid),
            },
        )
        .await
        .unwrap();
    drop(conn);
    assert_eq!(open(&env, &link).await.unwrap().state, PageState::Ready);
    env.services
        .subscriptions()
        .reissue_link(id, Actor::Client(client))
        .await
        .unwrap();
    assert_eq!(code(open(&env, &link).await), EXPIRED);

    let fresh = issue(&env, id, LinkSource::Checkout).await;
    env.remna.fail_on("get_user", Fault::Unavailable);
    assert_ne!(code(open(&env, &fresh).await), EXPIRED);
    assert!(open(&env, &fresh).await.is_ok());
    env.db.cleanup().await;
}

#[tokio::test]
async fn закончившаяся_подписка_не_отдаёт_ссылку_до_продления() {
    let Some(env) = env().await else { return };
    let client = telegram_client(&env.services, 5_093_119_009).await;
    let id = subscription(&env, client, 9009).await;
    let link = issue(&env, id, LinkSource::Email).await;
    let mut user = sample_user(9009, "sn_9009");
    let active = user.clone();
    user.status = sn_remnawave::UserStatus::Expired;
    user.expire_at = start() - Duration::days(1);
    env.remna.insert_user(user);
    let page = open(&env, &link).await.unwrap();
    assert_eq!(page.state, PageState::Ended);
    assert_eq!(page.subscription_url, None);
    assert_eq!(page.happ_link, None);
    env.remna.insert_user(active);
    assert_eq!(open(&env, &link).await.unwrap().state, PageState::Ready);
    env.db.cleanup().await;
}

#[tokio::test]
async fn чужую_подписку_не_открыть_и_не_отозвать() {
    let Some(env) = env().await else { return };
    let client = telegram_client(&env.services, 5_093_119_007).await;
    let stranger = telegram_client(&env.services, 5_093_119_008).await;
    let id = subscription(&env, client, 9007).await;
    let links = env.services.device_links();
    let link = issue(&env, id, LinkSource::Bot).await;
    assert!(
        links
            .issue_own(id, stranger, LinkSource::Bot)
            .await
            .is_err()
    );
    assert!(links.revoke_own(id, stranger).await.is_err());
    assert!(links.active_own(id, stranger).await.is_err());
    assert!(open(&env, &link).await.is_ok());
    for _ in 0..30 {
        links.issue_own(id, client, LinkSource::Bot).await.unwrap();
    }
    assert_eq!(
        code(links.issue_own(id, client, LinkSource::Bot).await),
        RATE_LIMITED
    );
    env.db.cleanup().await;
}
