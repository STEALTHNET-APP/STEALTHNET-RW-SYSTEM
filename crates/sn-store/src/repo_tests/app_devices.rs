use super::fixtures::*;
use crate::testing::{TestDb, test_store};
use crate::*;
use chrono::{Duration, SubsecRound, Utc};
use sn_domain::client::{IdentityKind, NewIdentity};
use sn_domain::ids::{ClientId, OrderId};
use sn_domain::subscription::{SubscriptionKind, SubscriptionStatus};

struct Guest<'a> {
    device: &'a [u8],
    fingerprint: Option<&'a [u8]>,
    network: Option<&'a [u8]>,
    trial: bool,
}

async fn guest(db: &mut impl Db, input: Guest<'_>) -> (ClientId, Option<OrderId>) {
    let client = client(db, &Person::NOBODY).await;
    let now = Utc::now().trunc_subsecs(0);
    let trial = match input.trial {
        true => Some(AppTrial {
            order_id: order(db, client, usd(100)).await,
            started_at: now,
            ends_at: now + Duration::days(3),
            variant: None,
        }),
        false => None,
    };
    db.app_devices()
        .create(&NewAppDevice {
            device_hash: input.device,
            client_id: client,
            fingerprint_hash: input.fingerprint,
            network_hash: input.network,
            info: &AppDeviceInfo {
                platform: Some("android".into()),
                ..AppDeviceInfo::default()
            },
            trial,
            trial_denied_reason: (!input.trial).then_some("ip_limit"),
            at: now,
        })
        .await
        .unwrap();
    (client, trial.map(|t| t.order_id))
}

fn plain(device: &[u8], trial: bool) -> Guest<'_> {
    Guest {
        device,
        fingerprint: None,
        network: None,
        trial,
    }
}

#[tokio::test]
async fn запись_устройства_одна_и_помнит_клиента() {
    let Some(db) = test_store().await else { return };
    let mut conn = db.store.conn().await.unwrap();
    let (client, order) = guest(&mut conn, plain(b"device-one", true)).await;
    let found = conn
        .app_devices()
        .by_device(b"device-one")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(found.client_id, client);
    assert_eq!(found.trial_order_id, order);
    assert_eq!(
        found.trial_ends_at.unwrap() - found.trial_started_at.unwrap(),
        Duration::days(3)
    );
    assert_eq!(found.trial_denied_reason, None);
    assert_eq!(found.bound_at, None);
    assert_eq!(
        conn.app_devices().by_client(client).await.unwrap(),
        Some(found)
    );
    assert_eq!(conn.app_devices().by_device(b"other").await.unwrap(), None);

    let later = Utc::now().trunc_subsecs(0) + Duration::hours(1);
    conn.app_devices()
        .seen(
            b"device-one",
            &AppDeviceInfo {
                app_version: Some("2.0".into()),
                ..AppDeviceInfo::default()
            },
            later,
        )
        .await
        .unwrap();
    conn.app_devices()
        .bound(b"device-one", later - Duration::hours(1))
        .await
        .unwrap();
    conn.app_devices()
        .bound(b"device-one", later)
        .await
        .unwrap();
    conn.app_devices()
        .await_email(client, "guest@example.com", Some("$argon2id$secret"))
        .await
        .unwrap();
    let found = conn.app_devices().by_client(client).await.unwrap().unwrap();
    assert_eq!(found.last_seen_at, later);
    assert_eq!(found.bound_at, Some(later));
    assert_eq!(found.pending_email.as_deref(), Some("guest@example.com"));
    let shown = format!("{found:?}");
    assert!(!shown.contains("secret"), "{shown}");
    assert!(!shown.contains("guest@example.com"), "{shown}");
    let kept: (Option<String>, Option<String>) =
        sqlx::query_as("SELECT platform, app_version FROM app_devices WHERE client_id = $1")
            .bind(client.0)
            .fetch_one(conn.conn())
            .await
            .unwrap();
    assert_eq!(kept, (Some("android".into()), Some("2.0".into())));
    conn.app_devices().forget_email(client).await.unwrap();
    let found = conn.app_devices().by_client(client).await.unwrap().unwrap();
    assert_eq!(found.pending_email, None);
    assert_eq!(found.pending_password_hash, None);

    let other = super::fixtures::client(&mut conn, &Person::NOBODY).await;
    let second = NewAppDevice {
        device_hash: b"device-two",
        client_id: client,
        fingerprint_hash: None,
        network_hash: None,
        info: &AppDeviceInfo::default(),
        trial: None,
        trial_denied_reason: None,
        at: later,
    };
    let err = conn.app_devices().create(&second).await.unwrap_err();
    assert_eq!(err.constraint(), Some("app_devices_client_key"));
    let same_device = NewAppDevice {
        device_hash: b"device-one",
        client_id: other,
        ..second
    };
    assert!(conn.app_devices().create(&same_device).await.is_err());
    drop(conn);
    db.cleanup().await;
}

#[tokio::test]
async fn гость_перестаёт_быть_гостем_с_первым_способом_входа() {
    let Some(db) = test_store().await else { return };
    let mut conn = db.store.conn().await.unwrap();
    let (guest, _) = guest(&mut conn, plain(b"device-one", true)).await;
    let usual = client(&mut conn, &Person::NOBODY).await;
    assert!(conn.app_devices().is_guest(guest).await.unwrap());
    assert!(!conn.app_devices().is_guest(usual).await.unwrap());
    let email = NewIdentity::new(IdentityKind::Email, "guest@example.com", true).unwrap();
    conn.clients().add_identity(guest, &email).await.unwrap();
    assert!(!conn.app_devices().is_guest(guest).await.unwrap());
    drop(conn);
    db.cleanup().await;
}

#[tokio::test]
async fn пробный_период_приложения_закрывает_обычный() {
    let Some(db) = test_store().await else { return };
    let mut conn = db.store.conn().await.unwrap();
    let (tried, _) = guest(&mut conn, plain(b"device-one", true)).await;
    let (refused, _) = guest(&mut conn, plain(b"device-two", false)).await;
    let login = |value: &str| vec![(IdentityKind::Email, value.to_string())];
    assert!(conn.trials().was_claimed(tried, &[]).await.unwrap());
    assert!(
        !conn
            .trials()
            .claim(tried, &login("a@example.com"))
            .await
            .unwrap()
    );
    assert!(!conn.trials().was_claimed(refused, &[]).await.unwrap());
    assert!(
        conn.trials()
            .claim(refused, &login("b@example.com"))
            .await
            .unwrap()
    );
    drop(conn);
    db.cleanup().await;
}

#[tokio::test]
async fn пробные_периоды_считаются_по_отпечатку_и_адресу() {
    let Some(db) = test_store().await else { return };
    let mut conn = db.store.conn().await.unwrap();
    for (device, trial) in [
        (b"device-a", true),
        (b"device-b", true),
        (b"device-c", false),
    ] {
        guest(
            &mut conn,
            Guest {
                device,
                fingerprint: trial.then_some(device.as_slice()),
                network: Some(b"network"),
                trial,
            },
        )
        .await;
    }
    let since = Utc::now() - Duration::days(1);
    let mut devices = conn.app_devices();
    assert_eq!(devices.trials_since(b"network", since).await.unwrap(), 2);
    assert_eq!(devices.trials_since(b"elsewhere", since).await.unwrap(), 0);
    assert_eq!(
        devices
            .trials_since(b"network", Utc::now() + Duration::hours(1))
            .await
            .unwrap(),
        0
    );
    assert!(devices.fingerprint_had_trial(b"device-a").await.unwrap());
    assert!(!devices.fingerprint_had_trial(b"device-c").await.unwrap());
    drop(conn);
    db.cleanup().await;
}

async fn expired(db: &TestDb, client: ClientId) -> bool {
    let mut conn = db.store.conn().await.unwrap();
    let id = subscription(
        &mut conn,
        client,
        Sub {
            kind: SubscriptionKind::Trial,
            status: Some(SubscriptionStatus::Expired),
            expire_at: Some(Utc::now() - Duration::days(200)),
            connected: true,
        },
    )
    .await;
    conn.subscriptions()
        .end_expired(Utc::now() - Duration::days(60), Utc::now(), 100)
        .await
        .unwrap();
    conn.subscriptions()
        .get(id)
        .await
        .unwrap()
        .ended_at
        .is_some()
}

#[tokio::test]
async fn давний_пробный_гостя_завершается_как_у_остальных() {
    let Some(db) = test_store().await else { return };
    let (tried, usual) = {
        let mut conn = db.store.conn().await.unwrap();
        let (tried, _) = guest(&mut conn, plain(b"device-one", true)).await;
        (tried, client(&mut conn, &Person::NOBODY).await)
    };
    assert!(expired(&db, tried).await);
    assert!(!expired(&db, usual).await);
    db.cleanup().await;
}

#[tokio::test]
async fn подписка_пробного_узнаётся_по_заказу() {
    let Some(db) = test_store().await else { return };
    let mut conn = db.store.conn().await.unwrap();
    let (tried, order) = guest(&mut conn, plain(b"device-one", true)).await;
    let sub = |kind| Sub {
        kind,
        status: None,
        expire_at: None,
        connected: false,
    };
    let trial = subscription(&mut conn, tried, sub(SubscriptionKind::Trial)).await;
    let paid = subscription(&mut conn, tried, sub(SubscriptionKind::Paid)).await;
    conn.orders()
        .set_subscription(order.unwrap(), trial)
        .await
        .unwrap();
    let mut devices = conn.app_devices();
    assert!(devices.trial_subscription(tried, trial).await.unwrap());
    assert!(!devices.trial_subscription(tried, paid).await.unwrap());
    drop(conn);
    db.cleanup().await;
}

#[tokio::test]
async fn удаление_клиента_стирает_запись_устройства() {
    let Some(db) = test_store().await else { return };
    let (gone, kept) = {
        let mut conn = db.store.conn().await.unwrap();
        let (gone, _) = guest(&mut conn, plain(b"device-one", true)).await;
        let (kept, _) = guest(&mut conn, plain(b"device-two", true)).await;
        sqlx::query("UPDATE clients SET deleted_at = now() WHERE id = $1")
            .bind(gone.0)
            .execute(conn.conn())
            .await
            .unwrap();
        (gone, kept)
    };
    let mut conn = db.store.conn().await.unwrap();
    assert_eq!(
        conn.app_devices().by_device(b"device-one").await.unwrap(),
        None,
        "удалённый клиент устройству больше не принадлежит"
    );
    let (fresh, _) = guest(&mut conn, plain(b"device-one", false)).await;
    assert_ne!(fresh, gone);
    sqlx::query("UPDATE clients SET deleted_at = now() WHERE id = $1")
        .bind(fresh.0)
        .execute(conn.conn())
        .await
        .unwrap();
    drop(conn);
    let mut tx = db.store.begin().await.unwrap();
    tx.clients().purge(&[fresh, kept]).await.unwrap();
    tx.commit().await.unwrap();
    let mut conn = db.store.conn().await.unwrap();
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM app_devices WHERE client_id = $1")
        .bind(fresh.0)
        .fetch_one(conn.conn())
        .await
        .unwrap();
    assert_eq!(left, 0);
    assert!(
        conn.app_devices()
            .by_device(b"device-two")
            .await
            .unwrap()
            .is_some()
    );
    drop(conn);
    db.cleanup().await;
}

#[tokio::test]
async fn закончившаяся_подписка_взявшего_один_вариант_завершается_как_у_остальных() {
    let Some(db) = test_store().await else { return };
    let tried = {
        let mut conn = db.store.conn().await.unwrap();
        let id = client(&mut conn, &Person::NOBODY).await;
        conn.clients()
            .add_identity(
                id,
                &NewIdentity::new(IdentityKind::Email, "one@example.com", true).unwrap(),
            )
            .await
            .unwrap();
        let identities = [(IdentityKind::Email, "one@example.com".to_string())];
        assert!(
            conn.trials()
                .claim_variant(id, &identities, 2, &[])
                .await
                .unwrap()
        );
        assert!(
            !conn
                .trials()
                .claim_variant(id, &identities, 2, &[])
                .await
                .unwrap()
        );
        let used = conn.trials().used(id, &identities).await.unwrap();
        assert!(!used.all && used.variants == [2] && used.earlier.is_empty());
        assert!(!conn.trials().claim(id, &identities).await.unwrap());
        id
    };
    assert!(expired(&db, tried).await);
    db.cleanup().await;
}
