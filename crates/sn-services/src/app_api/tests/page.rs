use super::*;
use sn_domain::ClientId;
use sn_domain::settings::{MultiSubscriptions, RenewalScope};
use sn_domain::subscription::{Subscription, SubscriptionStatus};
use sn_remnawave::RemnawaveApi;
use sn_remnawave::fake::panel_time;

pub(super) const IP: &str = "203.0.113.5";

async fn page_kit() -> Option<Kit> {
    let kit = app_kit().await?;
    configure(&kit, serde_json::json!({ "key_page": true })).await;
    Some(kit)
}

pub(super) fn link(subscription: &Subscription) -> String {
    let short = subscription
        .remna
        .as_ref()
        .and_then(|link| link.short_uuid.clone())
        .unwrap();
    format!("https://sub.example.com/{short}")
}

async fn plans(kit: &Kit, key: &str) -> AppResult<PagePlans> {
    kit.services.app_api().page_plans(key, &meta(IP)).await
}

async fn pay(kit: &Kit, key: &str, request: &PaymentRequest) -> AppResult<PaymentCreated> {
    let services = &kit.services;
    Box::pin(services.app_api().page_pay(key, request, &meta(IP))).await
}

pub(super) async fn payment(kit: &Kit, key: &str, id: Uuid) -> AppResult<PagePayment> {
    let app = kit.services.app_api();
    app.page_payment(key, &id.to_string(), &meta(IP)).await
}

pub(super) async fn fresh(kit: &Kit, subscription: &Subscription) -> Subscription {
    let mut conn = kit.services.store().conn().await.unwrap();
    conn.subscriptions().get(subscription.id).await.unwrap()
}

pub(super) async fn close(kit: &Kit, subscription: &Subscription) {
    let mut conn = kit.services.store().conn().await.unwrap();
    sqlx::query("UPDATE subscriptions SET ended_at = now() WHERE id = $1")
        .bind(subscription.id.0)
        .execute(conn.conn())
        .await
        .unwrap();
}

pub(super) async fn several(kit: &Kit, scope: RenewalScope) {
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
}

pub(super) async fn provision_with(
    kit: &Kit,
    owner: ClientId,
    tariff: &Tariff,
    days: u32,
    extra: u32,
) -> Subscription {
    credit(&kit.services, owner, 100_000).await;
    let cart = CartRequest {
        extra_devices: extra,
        ..cart(tariff, days, None)
    };
    let order = buy_with_balance(&kit.services, owner, cart).await;
    kit.services.fulfillment().run(order.id).await.unwrap();
    let order = order_by_public_id(&kit.services, order.public_id).await;
    subscription(&kit.services, &order).await
}

fn prices(plan: &PagePlan) -> Vec<(u32, serde_json::Value)> {
    plan.plan
        .options
        .iter()
        .map(|option| {
            (
                option.duration_days,
                serde_json::to_value(&option.price).unwrap(),
            )
        })
        .collect()
}

#[tokio::test]
async fn страница_подписки_видит_тарифы_только_при_своём_выключателе() {
    let Some(kit) = app_kit().await else { return };
    let single = plan_for(&kit, "Одно устройство", 1).await;
    plan_for(&kit, "Три устройства", 3).await;
    let owner = client(&kit.services, 8_001).await;
    let held = provision(&kit, owner, &single, 30).await;
    let key = link(&held);
    for config in [
        serde_json::json!({}),
        serde_json::json!({ "key_login": true }),
    ] {
        configure(&kit, config).await;
        let refusal = refused(plans(&kit, &key).await);
        assert_eq!(
            (refusal.status, refusal.code.as_ref()),
            (403, "key_page_disabled")
        );
        assert_eq!(
            code(pay(&kit, &key, &buy(&single, 30)).await),
            "key_page_disabled"
        );
        assert_eq!(
            code(payment(&kit, &key, Uuid::nil()).await),
            "key_page_disabled"
        );
    }
    configure(&kit, serde_json::json!({ "key_page": true })).await;
    let shown = plans(&kit, &key).await.unwrap();
    assert_eq!(shown.subscription.status, "active");
    assert_eq!(shown.subscription.expires_at, held.mirror.expire_at);
    assert_eq!(shown.subscription.device_limit, Some(1));
    assert_eq!(
        shown.subscription.tariff.as_ref().unwrap().name,
        "Одно устройство"
    );
    let listed: Vec<(&str, bool, u32, Option<u32>)> = shown
        .plans
        .iter()
        .map(|p| {
            (
                p.plan.name.as_str(),
                p.current,
                p.extra_devices,
                p.plan.device_limit,
            )
        })
        .collect();
    assert_eq!(
        listed,
        [
            ("Одно устройство", true, 0, Some(1)),
            ("Три устройства", false, 0, Some(3)),
        ]
    );
    let own = kit.services.app_api().plans(owner).await.unwrap();
    assert_eq!(
        shown
            .plans
            .iter()
            .map(|p| p.plan.clone())
            .collect::<Vec<_>>(),
        own.plans,
        "цены те же, что в приложении"
    );
    assert_eq!(shown.payment_methods, own.payment_methods);
    for (key, status, expected) in [
        (
            "https://sub.example.com/Zz11Yy22Xx33Ww44",
            404,
            "key_not_found",
        ),
        ("просто слова", 404, "key_not_found"),
        ("vless://id@203.0.113.7:443#NL", 400, "key_unsupported"),
    ] {
        let refusal = refused(plans(&kit, key).await);
        assert_eq!(
            (refusal.status, refusal.code.as_ref()),
            (status, expected),
            "{key}"
        );
    }
    let by = Actor::Admin(admin(&kit).await);
    kit.services.set_remna(Some(kit.remna.clone()));
    kit.services.clients().block(owner, None, by).await.unwrap();
    assert_eq!(code(plans(&kit, &key).await), "blocked");
    kit.db.cleanup().await;
}

#[tokio::test]
async fn оплата_на_странице_продлевает_подписку_и_не_трогает_остальное() {
    let Some(kit) = app_kit().await else { return };
    let config = serde_json::json!({
        "key_page": true,
        "free": true,
        "free_squad": squad(2).0.to_string(),
    });
    configure(&kit, config).await;
    let single = plan_for(&kit, "Одно устройство", 1).await;
    let owner = client(&kit.services, 8_002).await;
    let held = provision(&kit, owner, &single, 30).await;
    let ended = panel_time(Utc::now() - Duration::days(3));
    expire_in(&kit, &held, ended, SubscriptionStatus::Expired).await;
    let key = link(&held);
    let sessions = count(&kit, "client_sessions").await;

    let shown = plans(&kit, &key).await.unwrap();
    assert_eq!(shown.subscription.status, "expired");
    assert!(shown.plans[0].current);
    let paying = pay(&kit, &key, &buy(&single, 30)).await.unwrap();
    assert_eq!((paying.status, paying.device_limit), ("pending", Some(1)));
    let id = paying.payment_id.unwrap();
    assert_eq!(
        paying.payment_url.as_deref(),
        Some(format!("{PUBLIC_URL}/api/pay/{id}").as_str())
    );
    let invoice = kit.pay.invoices.lock().unwrap().last().unwrap().clone();
    assert!(
        !invoice.save_payment_method,
        "по ссылке мог заплатить не владелец: его карта для автопродления не сохраняется"
    );
    assert_eq!(
        invoice.return_url.as_deref(),
        Some(
            format!(
                "{PUBLIC_URL}{PAGE_RETURN_PATH}?order_id={}",
                paying.order_id
            )
            .as_str()
        ),
        "ссылка подписки платёжному сервису не уходит"
    );
    let waiting = payment(&kit, &key, id).await.unwrap();
    assert_eq!(
        (waiting.payment.status, waiting.payment.delivered),
        ("pending", false)
    );
    assert_eq!(waiting.subscription.status, "expired");

    mark_paid(&kit, id).await;
    deliver(&kit, paying.order_id).await;
    let paid = payment(&kit, &key, id).await.unwrap();
    assert_eq!(
        (paid.payment.status, paid.payment.delivered),
        ("paid", true)
    );
    assert!(paid.payment.vpn_profile.is_none());
    assert_eq!(paid.subscription.status, "active");
    let left = paid.subscription.expires_at.unwrap() - Utc::now();
    assert!(
        (left - Duration::days(30)).num_minutes().abs() <= 1,
        "{left}"
    );
    let after = fresh(&kit, &held).await;
    assert_eq!(link(&after), key, "ссылка осталась прежней");

    assert_eq!(count(&kit, "app_free_access").await, 0);
    assert_eq!(count(&kit, "app_devices").await, 0);
    assert_eq!(count(&kit, "app_key_sessions").await, 0);
    assert_eq!(count(&kit, "client_sessions").await, sessions);
    let users = kit.remna.users();
    assert_eq!(users.len(), 1, "второго пользователя в Remnawave нет");
    assert!(kit.remna.devices(users[0].id).is_empty());
    kit.db.cleanup().await;
}

#[tokio::test]
async fn продление_на_странице_сохраняет_докупленные_устройства() {
    let Some(kit) = page_kit().await else { return };
    let family = standard(&kit.services).await;
    let single = plan_for(&kit, "Одно устройство", 1).await;
    let owner = client(&kit.services, 8_003).await;
    let held = provision_with(&kit, owner, &family, 30, 2).await;
    assert_eq!((held.extra_devices, held.mirror.hwid_limit), (2, Some(5)));
    let key = link(&held);
    let shown = plans(&kit, &key).await.unwrap();
    let own = shown.plans.iter().find(|p| p.current).unwrap();
    assert_eq!((own.extra_devices, own.plan.device_limit), (2, Some(5)));
    assert_eq!(
        prices(own),
        [
            (30, serde_json::json!(4.97)),
            (90, serde_json::json!(12.93))
        ],
        "в цене и тариф, и два докупленных устройства"
    );
    let other = shown.plans.iter().find(|p| !p.current).unwrap();
    assert_eq!((other.extra_devices, other.plan.device_limit), (0, Some(1)));
    assert_eq!(prices(other)[0], (30, serde_json::json!(24.9)));

    let paying = pay(&kit, &key, &buy(&family, 90)).await.unwrap();
    assert_eq!(
        serde_json::to_value(&paying.amount).unwrap(),
        serde_json::json!(12.93),
        "счёт на ту же сумму, что на странице"
    );
    assert_eq!(paying.device_limit, Some(5));
    mark_paid(&kit, paying.payment_id.unwrap()).await;
    deliver(&kit, paying.order_id).await;
    let after = fresh(&kit, &held).await;
    assert_eq!((after.extra_devices, after.mirror.hwid_limit), (2, Some(5)));
    let added = after.mirror.expire_at.unwrap() - held.mirror.expire_at.unwrap();
    assert!((added - Duration::days(90)).num_seconds().abs() <= 1);

    let paying = pay(&kit, &key, &buy(&single, 30)).await.unwrap();
    assert_eq!(
        serde_json::to_value(&paying.amount).unwrap(),
        serde_json::json!(24.9)
    );
    assert_eq!(paying.device_limit, Some(1));
    kit.db.cleanup().await;
}

#[tokio::test]
async fn на_странице_видна_и_продлевается_только_её_подписка() {
    let Some(kit) = page_kit().await else { return };
    let plan = plan_for(&kit, "Одно устройство", 1).await;
    let other = plan_for(&kit, "Другая категория", 1).await;
    several(&kit, RenewalScope::Any).await;
    let owner = client(&kit.services, 8_004).await;
    let first = provision(&kit, owner, &plan, 90).await;
    let second = provision(&kit, owner, &other, 30).await;
    let stranger = client(&kit.services, 8_005).await;
    let foreign = provision(&kit, stranger, &plan, 30).await;

    let shown = plans(&kit, &link(&second)).await.unwrap();
    assert_eq!(
        shown.subscription.tariff.as_ref().unwrap().name,
        "Другая категория"
    );
    let marks: Vec<(&str, bool, bool)> = shown
        .plans
        .iter()
        .map(|p| {
            (
                p.plan.name.as_str(),
                p.current,
                p.plan.replaces_subscription,
            )
        })
        .collect();
    assert_eq!(
        marks,
        [
            ("Одно устройство", false, true),
            ("Другая категория", true, false),
        ]
    );
    let paying = pay(&kit, &link(&second), &buy(&other, 30)).await.unwrap();
    let id = paying.payment_id.unwrap();
    for (key, whose) in [
        (link(&first), "другая подписка того же клиента"),
        (link(&foreign), "подписка чужого клиента"),
    ] {
        let refusal = refused(payment(&kit, &key, id).await);
        assert_eq!(
            (refusal.status, refusal.code.as_ref()),
            (404, "not_found"),
            "{whose}"
        );
    }
    let app = kit.services.app_api();
    assert_eq!(
        code(
            app.page_payment(&link(&second), "не номер", &meta(IP))
                .await
        ),
        "not_found"
    );
    mark_paid(&kit, id).await;
    deliver(&kit, paying.order_id).await;
    let added =
        fresh(&kit, &second).await.mirror.expire_at.unwrap() - second.mirror.expire_at.unwrap();
    assert!((added - Duration::days(30)).num_seconds().abs() <= 1);
    assert_eq!(
        fresh(&kit, &first).await.mirror.expire_at,
        first.mirror.expire_at
    );

    several(&kit, RenewalScope::Own).await;
    let shown = plans(&kit, &link(&second)).await.unwrap();
    assert_eq!(shown.plans.len(), 1, "правило продления действует и здесь");
    assert_eq!(
        code(pay(&kit, &link(&second), &buy(&plan, 30)).await),
        "plan_not_for_subscription"
    );
    kit.db.cleanup().await;
}

#[tokio::test]
async fn без_нескольких_подписок_продлевается_та_чья_страница() {
    let Some(kit) = page_kit().await else { return };
    let plan = plan_for(&kit, "Одно устройство", 1).await;
    let other = plan_for(&kit, "Другая категория", 1).await;
    several(&kit, RenewalScope::Any).await;
    let owner = client(&kit.services, 8_006).await;
    let first = provision(&kit, owner, &plan, 30).await;
    let second = provision(&kit, owner, &other, 30).await;
    {
        let mut conn = kit.services.store().conn().await.unwrap();
        conn.settings()
            .set_as(
                keys::MULTI_SUBSCRIPTIONS,
                &MultiSubscriptions::default(),
                None,
            )
            .await
            .unwrap();
    }
    kit.services.reload().await.unwrap();
    kit.services.set_remna(Some(kit.remna.clone()));
    let paying = pay(&kit, &link(&first), &buy(&plan, 30)).await.unwrap();
    mark_paid(&kit, paying.payment_id.unwrap()).await;
    deliver(&kit, paying.order_id).await;
    let added =
        fresh(&kit, &first).await.mirror.expire_at.unwrap() - first.mirror.expire_at.unwrap();
    assert!((added - Duration::days(30)).num_seconds().abs() <= 1);
    assert_eq!(
        fresh(&kit, &second).await.mirror.expire_at,
        second.mirror.expire_at
    );
    kit.db.cleanup().await;
}

#[tokio::test]
async fn пробную_подписку_страница_меняет_на_платную_с_той_же_ссылкой() {
    let Some(kit) = page_kit().await else { return };
    let single = plan_for(&kit, "Одно устройство", 1).await;
    let guest = enter(&kit, DEVICE, IP).await;
    let owner = guest.login.principal.client_id;
    let trial = kit
        .services
        .app_api()
        .main_of(owner)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(trial.kind, SubscriptionKind::Trial);
    let family = plan_for(&kit, "Три устройства", 3).await;
    let shown = plans(&kit, &link(&trial)).await.unwrap();
    assert_eq!(shown.subscription.status, "trial");
    assert_eq!(shown.subscription.tariff, None);
    let open: Vec<(&str, bool, bool)> = shown
        .plans
        .iter()
        .map(|p| (p.plan.name.as_str(), p.plan.available, p.current))
        .collect();
    assert_eq!(
        open,
        [
            ("Одно устройство", true, false),
            ("Три устройства", false, false)
        ]
    );
    assert_eq!(
        code(pay(&kit, &link(&trial), &buy(&family, 30)).await),
        "account_required"
    );
    let paying = pay(&kit, &link(&trial), &buy(&single, 30)).await.unwrap();
    mark_paid(&kit, paying.payment_id.unwrap()).await;
    deliver(&kit, paying.order_id).await;
    let after = fresh(&kit, &trial).await;
    assert_eq!(after.kind, SubscriptionKind::Paid);
    assert_eq!(link(&after), link(&trial));
    kit.db.cleanup().await;
}

#[tokio::test]
async fn закрытая_подписка_и_почта_для_чека_на_странице() {
    let Some(kit) = page_kit().await else { return };
    let single = plan_for(&kit, "Одно устройство", 1).await;
    let owner = client(&kit.services, 8_007).await;
    let held = provision(&kit, owner, &single, 30).await;
    let key = link(&held);
    *kit.pay.wants_email.lock().unwrap() = true;
    let offered: Vec<String> = plans(&kit, &key)
        .await
        .unwrap()
        .payment_methods
        .into_iter()
        .map(|method| method.id)
        .collect();
    assert_eq!(
        offered,
        ["cryptopay"],
        "почту для чека по ссылке не спрашиваем"
    );
    let request = PaymentRequest {
        email: Some("stranger@example.com".into()),
        ..buy(&single, 30)
    };
    assert_eq!(
        code(pay(&kit, &key, &request).await),
        "payment_method_unavailable"
    );
    let saved = {
        let mut conn = kit.services.store().conn().await.unwrap();
        conn.clients().receipt_email(owner).await.unwrap()
    };
    assert_eq!(saved, None);
    *kit.pay.wants_email.lock().unwrap() = false;

    close(&kit, &held).await;
    let refusal = refused(plans(&kit, &key).await);
    assert_eq!(
        (refusal.status, refusal.code.as_ref()),
        (409, "subscription_closed")
    );
    provision(&kit, owner, &single, 30).await;
    assert_eq!(code(plans(&kit, &key).await), "key_outdated");
    kit.db.cleanup().await;
}

#[tokio::test]
async fn после_оплаты_клиент_возвращается_на_указанную_страницу() {
    let Some(kit) = page_kit().await else { return };
    let single = plan_for(&kit, "Одно устройство", 1).await;
    let owner = client(&kit.services, 8_008).await;
    let held = provision(&kit, owner, &single, 30).await;
    let paying = pay(&kit, &link(&held), &buy(&single, 30)).await.unwrap();
    let order = paying.order_id.to_string();
    let app = kit.services.app_api();
    let back = app.page_return(Some(&order)).await.unwrap();
    assert_eq!((back.status, back.link), (ReturnStatus::Pending, None));
    configure(
        &kit,
        serde_json::json!({
            "key_page": true,
            "return_link": "myapp://payment",
            "page_link": "https://sub.example.com/paid.html",
        }),
    )
    .await;
    let back = app.page_return(Some(&order)).await.unwrap();
    assert_eq!(
        back.link.as_deref(),
        Some(format!("https://sub.example.com/paid.html?status=pending&order_id={order}").as_str())
    );
    let back = app.payment_return(Some(&order)).await.unwrap();
    assert_eq!(
        back.link.as_deref(),
        Some(format!("myapp://payment?status=pending&order_id={order}").as_str()),
        "ссылка приложения прежняя"
    );
    app.pay(owner, &buy(&single, 30), None).await.unwrap();
    let invoice = kit.pay.invoices.lock().unwrap().last().unwrap().clone();
    assert!(invoice.save_payment_method, "у приложения карта как раньше");
    assert_eq!(
        invoice
            .return_url
            .as_deref()
            .map(|url| url.contains("/key/")),
        Some(false)
    );
    let back = app.page_return(Some("не номер")).await.unwrap();
    assert_eq!(
        back.link.as_deref(),
        Some("https://sub.example.com/paid.html?status=pending")
    );
    kit.db.cleanup().await;
}

pub(super) async fn vanish(kit: &Kit, subscription: &Subscription) {
    let sync = kit.services.remna_sync();
    assert!(sync.refresh_subscription(subscription.id).await.unwrap());
    let user = subscription.remna.as_ref().unwrap().user_id;
    kit.remna.delete_user(user).await.unwrap();
    assert!(!sync.refresh_subscription(subscription.id).await.unwrap());
}

#[tokio::test]
async fn страница_удалённого_пользователя_оживает_после_оплаты() {
    let Some(kit) = page_kit().await else { return };
    let single = plan_for(&kit, "Одно устройство", 1).await;
    let owner = client(&kit.services, 8_201).await;
    let held = provision(&kit, owner, &single, 30).await;
    let key = link(&held);
    vanish(&kit, &held).await;

    let paying = pay(&kit, &key, &buy(&single, 30)).await.unwrap();
    let id = paying.payment_id.unwrap();
    mark_paid(&kit, id).await;
    deliver(&kit, paying.order_id).await;

    let paid = payment(&kit, &key, id).await.unwrap();
    assert_eq!(
        (paid.payment.status, paid.payment.delivered),
        ("paid", true)
    );
    assert_eq!(paid.subscription.status, "active");
    assert!(plans(&kit, &key).await.unwrap().plans[0].current);
    let after = fresh(&kit, &held).await;
    assert_ne!(
        after.remna.as_ref().unwrap().user_id,
        held.remna.as_ref().unwrap().user_id
    );
    assert_eq!(link(&after), key);
    assert_eq!(kit.remna.users().len(), 1);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn вход_по_ключу_удалённого_пользователя_работает_после_оплаты() {
    let Some(kit) = app_kit().await else { return };
    let config = serde_json::json!({
        "key_login": true,
        "free": true,
        "free_squad": squad(2).0.to_string(),
    });
    configure(&kit, config).await;
    let single = plan_for(&kit, "Одно устройство", 1).await;
    let owner = client(&kit.services, 8_202).await;
    let held = provision(&kit, owner, &single, 30).await;
    let key = link(&held);
    let request = KeyRequest {
        key: key.clone(),
        device_id: Some(DEVICE.into()),
        info: info(),
    };
    let app = kit.services.app_api();
    let entered = app.key_login(&request, &meta(IP)).await.unwrap();
    let token = entered.login.token;
    vanish(&kit, &held).await;
    let me = session(&kit, &token).await.viewer();
    let waiting = app.status(me, None).await.unwrap();
    assert_eq!(waiting.subscription.status, "free");

    let paying = app.pay(me, &buy(&single, 30), None).await.unwrap();
    mark_paid(&kit, paying.payment_id.unwrap()).await;
    deliver(&kit, paying.order_id).await;

    let me = session(&kit, &token).await.viewer();
    assert_eq!(me.key.unwrap().subscription_id, held.id);
    let state = app.status(me, None).await.unwrap();
    assert_eq!(state.subscription.status, "active");
    assert_eq!(state.vpn_profile.subscription_url, Some(key));
    let again = app.key_login(&request, &meta(IP)).await.unwrap();
    assert_eq!(again.status.subscription.status, "active");
    assert_eq!(again.status.device_bound, Some(true));
    kit.db.cleanup().await;
}
