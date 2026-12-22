use super::*;
use crate::auth::ClientLogin;
use sn_domain::ClientId;
use sn_domain::settings::{MultiSubscriptions, RenewalScope};
use sn_domain::subscription::{Subscription, SubscriptionStatus};
use sn_remnawave::fake::panel_time;

const IP: &str = "203.0.113.5";

async fn key_kit() -> Option<Kit> {
    let kit = app_kit().await?;
    configure(&kit, serde_json::json!({ "key_login": true })).await;
    Some(kit)
}

fn by_key(key: &str, device: Option<&str>) -> KeyRequest {
    KeyRequest {
        key: key.to_string(),
        device_id: device.map(str::to_string),
        info: info(),
    }
}

async fn try_key(kit: &Kit, key: &str) -> AppResult<SignIn> {
    kit.services
        .app_api()
        .key_login(&by_key(key, None), &meta(IP))
        .await
}

async fn viewer(kit: &Kit, login: &ClientLogin) -> Viewer {
    session(kit, &login.token).await.viewer()
}

fn short(subscription: &Subscription) -> String {
    subscription
        .remna
        .as_ref()
        .and_then(|link| link.short_uuid.clone())
        .unwrap()
}

fn link(subscription: &Subscription) -> String {
    format!("https://sub.example.com/{}", short(subscription))
}

async fn mail(kit: &Kit, client: ClientId, email: &str) {
    let mut conn = kit.services.store().conn().await.unwrap();
    conn.clients()
        .add_identity(
            client,
            &NewIdentity {
                kind: IdentityKind::Email,
                value: email.into(),
                verified: true,
                meta: serde_json::Value::Null,
            },
        )
        .await
        .unwrap();
}

#[tokio::test]
async fn по_ключу_видны_только_подписка_и_оплата() {
    let Some(kit) = key_kit().await else { return };
    let family = plan_for(&kit, "Три устройства", 3).await;
    let owner = client(&kit.services, 7_001).await;
    mail(&kit, owner, "alex@example.com").await;
    let paid = provision(&kit, owner, &family, 30).await;

    configure(&kit, serde_json::json!({})).await;
    let refusal = refused(try_key(&kit, &link(&paid)).await);
    assert_eq!(
        (refusal.status, refusal.code.as_ref()),
        (403, "key_login_disabled")
    );
    configure(&kit, serde_json::json!({ "key_login": true })).await;

    for (key, status, expected) in [
        (
            "https://sub.example.com/нетТакойСсылки",
            404,
            "key_not_found",
        ),
        (
            "https://sub.example.com/Zz11Yy22Xx33Ww44",
            404,
            "key_not_found",
        ),
        ("просто слова", 404, "key_not_found"),
        (
            "vless://id@203.0.113.7:443?type=tcp#NL",
            400,
            "key_unsupported",
        ),
    ] {
        let refusal = refused(try_key(&kit, key).await);
        assert_eq!(
            (refusal.status, refusal.code.as_ref()),
            (status, expected),
            "{key}"
        );
    }

    let app = kit.services.app_api();
    let entered = app
        .key_login(
            &by_key(&format!(" {} ", link(&paid)), Some(DEVICE)),
            &meta(IP),
        )
        .await
        .unwrap();
    let state = &entered.status;
    assert_eq!(state.user_type, UserType::Key);
    assert_eq!(
        (state.email.as_deref(), state.pending_email.as_deref()),
        (None, None)
    );
    assert_eq!(state.subscription.status, "active");
    assert!(!state.subscription.trial_available);
    assert_eq!(state.device_bound, Some(true));
    assert_eq!(
        entered.device.as_ref().unwrap().status,
        Registered::Registered
    );
    let user = paid.remna.as_ref().unwrap().user_id;
    assert_eq!(kit.remna.devices(user).len(), 1);
    assert_eq!(
        try_key(&kit, &short(&paid)).await.unwrap().status.user_id,
        state.user_id,
        "подходит и сам токен"
    );

    let auth = kit.services.auth();
    assert!(
        matches!(
            auth.client_session(&entered.login.token).await,
            Err(ServiceError::Unauthorized)
        ),
        "в личный кабинет этот вход не пускает"
    );
    let held = session(&kit, &entered.login.token).await;
    assert!(!held.principal.full_access);
    assert_eq!(held.key.unwrap().subscription_id, paid.id);
    let next = app.refresh(&held, &meta(IP)).await.unwrap();
    let after = session(&kit, &next.token).await;
    assert_eq!(after.key.unwrap().subscription_id, paid.id);
    assert_ne!(after.key, held.key);

    let full = app.status(owner, None).await.unwrap();
    assert_eq!(full.email.as_deref(), Some("alex@example.com"));
    kit.db.cleanup().await;
}

#[tokio::test]
async fn новая_ссылка_закрывает_входы_по_старой() {
    let Some(kit) = key_kit().await else { return };
    let plan = plan_for(&kit, "Одно устройство", 1).await;
    let owner = client(&kit.services, 7_002).await;
    let paid = provision(&kit, owner, &plan, 30).await;
    let old = link(&paid);
    let entered = try_key(&kit, &old).await.unwrap();
    viewer(&kit, &entered.login).await;
    kit.services
        .subscriptions()
        .reissue_link(paid.id, Actor::System)
        .await
        .unwrap();
    assert!(
        matches!(
            kit.services.auth().app_session(&entered.login.token).await,
            Err(ServiceError::Unauthorized)
        ),
        "вход по старой ссылке закрыт"
    );
    assert_eq!(code(try_key(&kit, &old).await), "key_not_found");
    let fresh = {
        let mut conn = kit.services.store().conn().await.unwrap();
        conn.subscriptions().get(paid.id).await.unwrap()
    };
    assert_ne!(short(&fresh), short(&paid));
    let entered = try_key(&kit, &link(&fresh)).await.unwrap();

    let by = Actor::Admin(admin(&kit).await);
    kit.services.set_remna(Some(kit.remna.clone()));
    kit.services.clients().block(owner, None, by).await.unwrap();
    assert_eq!(code(try_key(&kit, &link(&fresh)).await), "blocked");
    assert!(
        kit.services
            .auth()
            .app_session(&entered.login.token)
            .await
            .is_err()
    );
    kit.db.cleanup().await;
}

#[tokio::test]
async fn оплата_по_ключу_продлевает_именно_эту_подписку() {
    let Some(kit) = key_kit().await else { return };
    let plan = plan_for(&kit, "Одно устройство", 1).await;
    let other = plan_for(&kit, "Другая категория", 1).await;
    {
        let mut conn = kit.services.store().conn().await.unwrap();
        conn.settings()
            .set_as(
                keys::MULTI_SUBSCRIPTIONS,
                &MultiSubscriptions {
                    enabled: true,
                    ..Default::default()
                },
                None,
            )
            .await
            .unwrap();
    }
    kit.services.reload().await.unwrap();
    kit.services.set_remna(Some(kit.remna.clone()));
    let owner = client(&kit.services, 7_003).await;
    let first = provision(&kit, owner, &plan, 90).await;
    let second = provision(&kit, owner, &other, 30).await;
    assert_ne!(first.id, second.id);
    let entered = try_key(&kit, &link(&second)).await.unwrap();
    let me = viewer(&kit, &entered.login).await;
    assert_eq!(me.key.unwrap().subscription_id, second.id);
    let app = kit.services.app_api();
    let before = app.status(me, None).await.unwrap();
    assert_eq!(
        before.subscription.tariff.as_ref().unwrap().name,
        "Другая категория"
    );
    let paying = app.pay(me, &buy(&other, 30), None).await.unwrap();
    mark_paid(&kit, paying.payment_id.unwrap()).await;
    deliver(&kit, paying.order_id).await;
    let paid = app.payment(me, &paying.order_id.to_string()).await.unwrap();
    let expires = paid.subscription.unwrap().expires_at.unwrap();
    let expected = before.subscription.expires_at.unwrap() + Duration::days(30);
    assert!((expires - expected).num_seconds().abs() <= 1);
    let untouched = {
        let mut conn = kit.services.store().conn().await.unwrap();
        conn.subscriptions().get(first.id).await.unwrap()
    };
    assert_eq!(untouched.mirror.expire_at, first.mirror.expire_at);

    *kit.pay.wants_email.lock().unwrap() = true;
    let offered = |plans: Plans| -> Vec<String> {
        let found = plans.payment_methods.into_iter();
        found.map(|method| method.id).collect()
    };
    let plans = app.plans(me).await.unwrap();
    assert_eq!(plans.user_type, UserType::Key);
    assert_eq!(
        offered(plans),
        ["cryptopay"],
        "чужая почта не станет адресом чеков"
    );
    let mut request = buy(&other, 30);
    request.email = Some("stranger@example.com".into());
    assert_eq!(
        code(app.pay(me, &request, None).await),
        "payment_method_unavailable"
    );
    assert!(
        offered(app.plans(owner).await.unwrap()).contains(&format!("{TEST_PAY}:sbp")),
        "владельцу кабинета способ доступен"
    );
    let saved = {
        let mut conn = kit.services.store().conn().await.unwrap();
        conn.clients().receipt_email(owner).await.unwrap()
    };
    assert_eq!(saved, None);
    kit.db.cleanup().await;
}

async fn close(kit: &Kit, subscription: &Subscription) {
    let mut conn = kit.services.store().conn().await.unwrap();
    sqlx::query("UPDATE subscriptions SET ended_at = now() WHERE id = $1")
        .bind(subscription.id.0)
        .execute(conn.conn())
        .await
        .unwrap();
}

#[tokio::test]
async fn по_закрытой_подписке_можно_войти_и_купить_новую() {
    let Some(kit) = key_kit().await else { return };
    let plan = plan_for(&kit, "Одно устройство", 1).await;
    let owner = client(&kit.services, 7_004).await;
    let old = provision(&kit, owner, &plan, 30).await;
    expire_in(
        &kit,
        &old,
        panel_time(Utc::now() - Duration::days(40)),
        SubscriptionStatus::Expired,
    )
    .await;
    close(&kit, &old).await;
    let entered = try_key(&kit, &link(&old)).await.unwrap();
    assert_eq!(entered.status.subscription.status, "expired");
    let me = viewer(&kit, &entered.login).await;
    let app = kit.services.app_api();
    let paying = app.pay(me, &buy(&plan, 30), None).await.unwrap();
    mark_paid(&kit, paying.payment_id.unwrap()).await;
    deliver(&kit, paying.order_id).await;
    let now = viewer(&kit, &entered.login).await;
    let fresh = now.key.unwrap().subscription_id;
    assert_ne!(fresh, old.id, "вход перешёл на купленную подписку");
    let state = app.status(now, None).await.unwrap();
    assert_eq!(state.subscription.status, "active");
    assert!(state.vpn_profile.config.is_some());
    assert_eq!(viewer(&kit, &entered.login).await, now);

    let refusal = refused(try_key(&kit, &link(&old)).await);
    assert_eq!(
        (refusal.status, refusal.code.as_ref()),
        (409, "key_outdated")
    );
    kit.db.cleanup().await;
}

#[tokio::test]
async fn по_ключу_без_подписки_работает_бесплатный_доступ() {
    let Some(kit) = key_kit().await else { return };
    configure(
        &kit,
        serde_json::json!({
            "key_login": true,
            "free": true,
            "free_squad": squad(2).0.to_string(),
        }),
    )
    .await;
    let plan = plan_for(&kit, "Одно устройство", 1).await;
    let owner = client(&kit.services, 7_005).await;
    let old = provision(&kit, owner, &plan, 30).await;
    expire_in(
        &kit,
        &old,
        panel_time(Utc::now() - Duration::days(3)),
        SubscriptionStatus::Expired,
    )
    .await;
    let entered = kit
        .services
        .app_api()
        .key_login(&by_key(&link(&old), Some(DEVICE)), &meta(IP))
        .await
        .unwrap();
    let state = &entered.status;
    assert_eq!(state.user_type, UserType::Key);
    assert_eq!(state.subscription.status, "free");
    assert_eq!(state.device_bound, Some(true));
    let free = state.vpn_profile.config.clone().unwrap();
    assert_eq!(
        code(try_key(&kit, &free).await),
        "key_not_found",
        "ссылка бесплатного доступа ключом не служит"
    );
    let full = kit.services.app_api().status(owner, None).await.unwrap();
    assert_eq!(full.vpn_profile.config, Some(free));
    kit.db.cleanup().await;
}

#[tokio::test]
async fn правило_продления_сужает_тарифы_приложения_и_закрывает_оплату_другого() {
    let Some(kit) = key_kit().await else { return };
    let own = plan_for(&kit, "Одно устройство", 1).await;
    let other = plan_for(&kit, "Два устройства", 2).await;
    let owner = client(&kit.services, 7_005).await;
    let held = provision(&kit, owner, &own, 30).await;
    let entered = try_key(&kit, &link(&held)).await.unwrap();
    let me = viewer(&kit, &entered.login).await;
    let app = kit.services.app_api();
    let names = async || -> Vec<String> {
        let found = app.plans(me).await.unwrap().plans.into_iter();
        found.map(|plan| plan.name).collect()
    };
    for (scope, expected) in [
        (RenewalScope::Any, vec!["Одно устройство", "Два устройства"]),
        (RenewalScope::Category, vec!["Одно устройство"]),
        (RenewalScope::Own, vec!["Одно устройство"]),
    ] {
        {
            let mut conn = kit.services.store().conn().await.unwrap();
            conn.settings()
                .set_as(
                    keys::MULTI_SUBSCRIPTIONS,
                    &MultiSubscriptions::new(true, scope),
                    None,
                )
                .await
                .unwrap();
        }
        kit.services.reload().await.unwrap();
        kit.services.set_remna(Some(kit.remna.clone()));
        assert_eq!(names().await, expected, "{scope:?}");
    }
    let refusal = refused(app.pay(me, &buy(&other, 30), None).await);
    assert_eq!(
        (refusal.status, refusal.code.as_ref()),
        (409, "plan_not_for_subscription")
    );
    app.pay(me, &buy(&own, 30), None).await.unwrap();
    kit.db.cleanup().await;
}

async fn several(kit: &Kit, on: bool) {
    {
        let mut conn = kit.services.store().conn().await.unwrap();
        conn.settings()
            .set_as(
                keys::MULTI_SUBSCRIPTIONS,
                &MultiSubscriptions::new(on, RenewalScope::Any),
                None,
            )
            .await
            .unwrap();
    }
    kit.services.reload().await.unwrap();
    kit.services.set_remna(Some(kit.remna.clone()));
}

async fn fresh(kit: &Kit, subscription: &Subscription) -> Subscription {
    let mut conn = kit.services.store().conn().await.unwrap();
    conn.subscriptions().get(subscription.id).await.unwrap()
}

async fn added_days(kit: &Kit, held: [&Subscription; 2]) -> [i64; 2] {
    let mut days = [0; 2];
    for (days, before) in days.iter_mut().zip(held) {
        let after = fresh(kit, before).await.mirror.expire_at.unwrap();
        let added = after - before.mirror.expire_at.unwrap();
        *days = (added + Duration::hours(1)).num_days();
    }
    days
}

async fn renew(kit: &Kit, viewer: impl Into<Viewer>, tariff: &Tariff, keep: bool) {
    let app = kit.services.app_api();
    let request = buy(tariff, 30);
    let paying = match keep {
        true => Box::pin(app.pay_with_devices(viewer, &request, None)).await,
        false => Box::pin(app.pay(viewer, &request, None)).await,
    }
    .unwrap();
    mark_paid(kit, paying.payment_id.unwrap()).await;
    deliver(kit, paying.order_id).await;
}

async fn replaced(kit: &Kit, viewer: impl Into<Viewer>) -> Vec<(String, bool)> {
    let plans = kit.services.app_api().plans(viewer).await.unwrap().plans;
    plans
        .into_iter()
        .map(|plan| (plan.name, plan.replaces_subscription))
        .collect()
}

fn marks(own: bool, other: bool) -> Vec<(String, bool)> {
    vec![
        ("Одно устройство".into(), own),
        ("Другая категория".into(), other),
    ]
}

#[tokio::test]
async fn без_нескольких_подписок_по_ключу_продлевается_подписка_ключа() {
    let Some(kit) = key_kit().await else { return };
    let plan = plan_for(&kit, "Одно устройство", 1).await;
    several(&kit, true).await;
    let owner = client(&kit.services, 7_006).await;
    let first = provision(&kit, owner, &plan, 30).await;
    let second = provision(&kit, owner, &plan, 30).await;
    assert_ne!(first.id, second.id);
    several(&kit, false).await;
    let held = [&first, &second];

    let entered = try_key(&kit, &link(&first)).await.unwrap();
    let me = viewer(&kit, &entered.login).await;
    renew(&kit, me, &plan, false).await;
    assert_eq!(added_days(&kit, held).await, [30, 0], "обычная оплата");
    renew(&kit, me, &plan, true).await;
    assert_eq!(
        added_days(&kit, held).await,
        [60, 0],
        "сохранять нечего, но подписка та же"
    );
    assert_eq!(
        viewer(&kit, &entered.login).await,
        me,
        "вход остался на своей подписке"
    );

    let newer = try_key(&kit, &link(&second)).await.unwrap();
    let newer = viewer(&kit, &newer.login).await;
    renew(&kit, newer, &plan, false).await;
    assert_eq!(added_days(&kit, held).await, [60, 30]);
    renew(&kit, owner, &plan, false).await;
    assert_eq!(
        added_days(&kit, held).await,
        [60, 60],
        "без ключа продлевается самая новая, как раньше"
    );
    kit.db.cleanup().await;
}

#[tokio::test]
async fn по_ключу_о_замене_предупреждают_для_подписки_ключа() {
    let Some(kit) = key_kit().await else { return };
    let plan = plan_for(&kit, "Одно устройство", 1).await;
    let other = plan_for(&kit, "Другая категория", 1).await;
    several(&kit, true).await;
    let owner = client(&kit.services, 7_007).await;
    let first = provision(&kit, owner, &plan, 90).await;
    let second = provision(&kit, owner, &other, 30).await;
    let by_first = try_key(&kit, &link(&first)).await.unwrap();
    let by_first = viewer(&kit, &by_first.login).await;
    let by_second = try_key(&kit, &link(&second)).await.unwrap();
    let by_second = viewer(&kit, &by_second.login).await;
    for on in [true, false] {
        several(&kit, on).await;
        assert_eq!(replaced(&kit, by_first).await, marks(false, true), "{on}");
        assert_eq!(replaced(&kit, by_second).await, marks(true, false), "{on}");
    }
    assert_eq!(
        replaced(&kit, owner).await,
        marks(false, false),
        "без ключа у каждой категории своя подписка, как раньше"
    );

    renew(&kit, by_first, &other, false).await;
    let changed = fresh(&kit, &first).await;
    assert_eq!(changed.tariff_id, Some(other.id));
    let left = changed.mirror.expire_at.unwrap() - Utc::now();
    assert!(
        (left - Duration::days(30)).num_minutes().abs() <= 1,
        "оставшиеся дни не перенеслись, об этом и предупреждали: {left}"
    );
    assert_eq!(
        fresh(&kit, &second).await.mirror.expire_at,
        second.mirror.expire_at
    );
    kit.db.cleanup().await;
}

#[tokio::test]
async fn закрытая_после_входа_подписка_уступает_место_действующей() {
    let Some(kit) = key_kit().await else { return };
    let plan = plan_for(&kit, "Одно устройство", 1).await;
    let other = plan_for(&kit, "Другая категория", 1).await;
    several(&kit, true).await;
    let owner = client(&kit.services, 7_008).await;
    let first = provision(&kit, owner, &plan, 30).await;
    let second = provision(&kit, owner, &other, 30).await;
    several(&kit, false).await;
    let entered = try_key(&kit, &link(&first)).await.unwrap();
    close(&kit, &first).await;
    let me = viewer(&kit, &entered.login).await;
    assert_eq!(me.key.unwrap().subscription_id, first.id);
    assert_eq!(replaced(&kit, me).await, marks(true, false));
    renew(&kit, me, &other, false).await;
    assert_eq!(added_days(&kit, [&first, &second]).await, [0, 30]);
    assert_eq!(
        viewer(&kit, &entered.login)
            .await
            .key
            .unwrap()
            .subscription_id,
        second.id,
        "вход перешёл на оплаченную подписку"
    );
    kit.db.cleanup().await;
}

#[tokio::test]
async fn за_отключённую_подписку_ключа_не_платят_и_другую_не_продлевают() {
    let Some(kit) = key_kit().await else { return };
    let plan = plan_for(&kit, "Одно устройство", 1).await;
    several(&kit, true).await;
    let owner = client(&kit.services, 7_009).await;
    let first = provision(&kit, owner, &plan, 30).await;
    let second = provision(&kit, owner, &plan, 30).await;
    several(&kit, false).await;
    let entered = try_key(&kit, &link(&first)).await.unwrap();
    let me = viewer(&kit, &entered.login).await;
    set_user(&kit, &first, |user| {
        user.status = SubscriptionStatus::Disabled.into();
    })
    .await;
    let orders = count(&kit, "orders").await;
    let app = kit.services.app_api();
    for keep in [false, true] {
        let request = buy(&plan, 30);
        let refusal = refused(match keep {
            true => Box::pin(app.pay_with_devices(me, &request, None)).await,
            false => Box::pin(app.pay(me, &request, None)).await,
        });
        assert_eq!(
            (refusal.status, refusal.code.as_ref()),
            (400, "subscription_disabled")
        );
    }
    assert_eq!(count(&kit, "orders").await, orders, "счёт не выставлен");
    renew(&kit, owner, &plan, false).await;
    assert_eq!(
        added_days(&kit, [&first, &second]).await,
        [0, 30],
        "без ключа, как раньше, продлевается новая"
    );
    kit.db.cleanup().await;
}
