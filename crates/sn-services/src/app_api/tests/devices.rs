use super::*;
use crate::client_discounts::DiscountInput;
use crate::promotions::PromotionInput;
use crate::subscriptions::LimitsChange;
use serde_json::{Value, json};
use sn_domain::ClientId;
use sn_domain::settings::{MultiSubscriptions, RenewalScope};
use sn_domain::subscription::{Subscription, SubscriptionStatus};
use sn_domain::tariff::ExtraDevices;
use sn_remnawave::fake::panel_time;

const IP: &str = "203.0.113.5";

async fn solo(kit: &Kit, name: &str) -> Tariff {
    let category = category(&kit.services, name).await;
    let period = |days, usd| NewPeriod {
        id: None,
        traffic_limit_bytes: None,
        days,
        prices: CurrencyPrices {
            usd: Some(usd),
            rub: None,
        },
        stars: None,
        sort: 0,
        active: true,
    };
    let mut conn = kit.services.store().conn().await.unwrap();
    conn.tariffs()
        .create(&NewTariff {
            traffic_addon: None,
            category_id: category,
            name: name.into(),
            description: None,
            on_sale: true,
            sort: 0,
            devices: DevicePolicy {
                included: 1,
                extra: Some(ExtraDevices {
                    max: 5,
                    monthly: CurrencyPrices {
                        usd: Some(490),
                        rub: None,
                    },
                    monthly_stars: None,
                    offer_new: true,
                }),
            },
            traffic: TrafficPolicy::UNLIMITED,
            squads: vec![squad(1)],
            external_squad: None,
            periods: vec![period(30, 2_490), period(90, 5_999)],
        })
        .await
        .unwrap()
}

async fn held(kit: &Kit, owner: ClientId, tariff: &Tariff, days: u32, extra: u32) -> Subscription {
    credit(&kit.services, owner, 100_000).await;
    let cart = CartRequest {
        extra_devices: extra,
        ..cart(tariff, days, None)
    };
    let order = buy_with_balance(&kit.services, owner, cart).await;
    deliver(kit, order.public_id).await;
    let order = order_by_public_id(&kit.services, order.public_id).await;
    subscription(&kit.services, &order).await
}

async fn fresh(kit: &Kit, subscription: &Subscription) -> Subscription {
    let mut conn = kit.services.store().conn().await.unwrap();
    conn.subscriptions().get(subscription.id).await.unwrap()
}

async fn give(kit: &Kit, subscription: &Subscription, extra: u32, limit: i64) -> Subscription {
    {
        let mut conn = kit.services.store().conn().await.unwrap();
        conn.subscriptions()
            .set_extra_devices(subscription.id, extra)
            .await
            .unwrap();
    }
    set_user(kit, subscription, |user| {
        user.hwid_device_limit = Some(limit);
    })
    .await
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

async fn sell_devices(kit: &Kit, on: bool) {
    kit.services
        .modules()
        .set_enabled(kit.services.store(), ModuleId::Options, on, None)
        .await
        .unwrap();
}

async fn hold(kit: &Kit, subscription: &Subscription) -> Option<(i32, i32)> {
    let mut conn = kit.services.store().conn().await.unwrap();
    sqlx::query_as(
        "SELECT held_limit, limit_after FROM subscription_device_holds WHERE subscription_id = $1",
    )
    .bind(subscription.id.0)
    .fetch_optional(conn.conn())
    .await
    .unwrap()
}

async fn keep(
    kit: &Kit,
    viewer: impl Into<Viewer>,
    request: &PaymentRequest,
) -> AppResult<PaymentCreated> {
    let app = kit.services.app_api();
    Box::pin(app.pay_with_devices(viewer, request, None)).await
}

async fn plain(
    kit: &Kit,
    viewer: impl Into<Viewer>,
    request: &PaymentRequest,
) -> AppResult<PaymentCreated> {
    let app = kit.services.app_api();
    Box::pin(app.pay(viewer, request, None)).await
}

async fn settle(kit: &Kit, paying: &PaymentCreated) {
    mark_paid(kit, paying.payment_id.unwrap()).await;
    deliver(kit, paying.order_id).await;
}

fn by_key(owner: ClientId, subscription: &Subscription) -> Viewer {
    Viewer {
        client_id: owner,
        key: Some(KeyAccess {
            session_id: None,
            subscription_id: subscription.id,
        }),
    }
}

fn plan_of(plans: &Plans, tariff: &Tariff) -> AppPlan {
    let id = tariff.id.to_string();
    plans.plans.iter().find(|p| p.id == id).cloned().unwrap()
}

async fn offered(kit: &Kit, viewer: impl Into<Viewer>, tariff: &Tariff) -> AppPlan {
    let app = kit.services.app_api();
    plan_of(&app.plans(viewer).await.unwrap(), tariff)
}

fn prices(options: &[AppOption]) -> Vec<(u32, Value)> {
    options
        .iter()
        .map(|option| (option.duration_days, json!(option.price)))
        .collect()
}

fn extended(plan: &AppPlan) -> (u32, Option<u32>, Vec<(u32, Value)>) {
    let with = plan.with_extra_devices.as_ref().unwrap();
    (with.extra_devices, with.device_limit, prices(&with.options))
}

fn billed(paying: &PaymentCreated) -> (Value, Option<u32>) {
    (json!(paying.amount), paying.device_limit)
}

fn added_days(before: &Subscription, after: &Subscription) -> f64 {
    let added = after.mirror.expire_at.unwrap() - before.mirror.expire_at.unwrap();
    (added.num_seconds() as f64 / 86_400.0 * 100.0).round() / 100.0
}

#[tokio::test]
async fn докупленные_показаны_отдельно_а_прежние_поля_не_меняются() {
    let Some(kit) = app_kit().await else { return };
    let tariff = solo(&kit, "Одно устройство").await;
    let family = plan_for(&kit, "Три устройства", 3).await;
    let owner = client(&kit.services, 9_101).await;
    held(&kit, owner, &tariff, 30, 2).await;
    let neighbour = client(&kit.services, 9_102).await;
    held(&kit, neighbour, &tariff, 30, 0).await;

    let app = kit.services.app_api();
    let mut shown = app.plans(owner).await.unwrap();
    let own = plan_of(&shown, &tariff);
    assert_eq!(own.device_limit, Some(1));
    assert_eq!(
        prices(&own.options),
        [(30, json!(24.9)), (90, json!(59.99))]
    );
    assert_eq!(
        serde_json::to_value(&own.with_extra_devices).unwrap(),
        json!({
            "extra_devices": 2,
            "device_limit": 3,
            "options": [
                {
                    "id": own.options[0].id,
                    "duration_days": 30,
                    "price": 34.7,
                    "price_per_month": null
                },
                {
                    "id": own.options[1].id,
                    "duration_days": 90,
                    "price": 89.39,
                    "price_per_month": 29.8
                }
            ]
        })
    );
    assert_eq!(plan_of(&shown, &family).with_extra_devices, None);

    let ordinary = app.plans(neighbour).await.unwrap();
    let text = serde_json::to_string(&ordinary).unwrap();
    assert!(!text.contains("extra_devices"), "{text}");
    for plan in &mut shown.plans {
        plan.with_extra_devices = None;
    }
    assert_eq!(
        serde_json::to_string(&shown).unwrap(),
        text,
        "остальной ответ такой же, как у клиента без докупленных"
    );
    kit.db.cleanup().await;
}

#[tokio::test]
async fn продление_с_докупленными_входит_в_счёт_и_сохраняет_их() {
    let Some(kit) = app_kit().await else { return };
    let tariff = solo(&kit, "Одно устройство").await;
    let owner = client(&kit.services, 9_103).await;
    let before = held(&kit, owner, &tariff, 30, 2).await;
    assert_eq!(
        (before.extra_devices, before.mirror.hwid_limit),
        (2, Some(3))
    );

    let paying = keep(&kit, owner, &buy(&tariff, 30)).await.unwrap();
    assert_eq!(
        (paying.status, paying.currency, paying.duration_days),
        ("pending", "USD", 30)
    );
    assert_eq!(billed(&paying), (json!(34.7), Some(3)));
    let invoice = kit.pay.invoices.lock().unwrap().last().unwrap().clone();
    assert_eq!(invoice.amount, Amount::new(3_470, PayCurrency::Usd));
    assert!(invoice.save_payment_method, "карта как у обычной оплаты");
    assert_eq!(
        invoice.return_url,
        Some(format!(
            "{PUBLIC_URL}{RETURN_PATH}?order_id={}",
            paying.order_id
        ))
    );
    settle(&kit, &paying).await;
    let after = fresh(&kit, &before).await;
    assert_eq!(
        (after.extra_devices, after.device_limit),
        (2, None),
        "докупленные остались за подпиской"
    );
    assert_eq!(after.mirror.hwid_limit, Some(3));
    assert_eq!(added_days(&before, &after), 30.0);
    assert_eq!(hold(&kit, &before).await, None, "предел не временный");
    kit.services
        .subscriptions()
        .release_held_devices(Utc::now() + Duration::days(90))
        .await
        .unwrap();
    assert_eq!(remna_user(&kit, &after).await.hwid_device_limit, Some(3));

    let again = keep(&kit, owner, &buy(&tariff, 90)).await.unwrap();
    assert_eq!(billed(&again), (json!(89.39), Some(3)));
    kit.db.cleanup().await;
}

#[tokio::test]
async fn без_признака_продление_идёт_как_раньше() {
    let Some(kit) = app_kit().await else { return };
    let tariff = solo(&kit, "Одно устройство").await;
    let owner = client(&kit.services, 9_104).await;
    let before = held(&kit, owner, &tariff, 30, 2).await;
    let paying = plain(&kit, owner, &buy(&tariff, 30)).await.unwrap();
    assert_eq!(billed(&paying), (json!(24.9), Some(1)));
    settle(&kit, &paying).await;
    let after = fresh(&kit, &before).await;
    assert_eq!(after.extra_devices, 0);
    assert_eq!(added_days(&before, &after), 30.0);
    assert_eq!(
        hold(&kit, &before).await,
        Some((3, 1)),
        "три места держатся только до конца уже оплаченного срока"
    );
    assert_eq!(
        offered(&kit, owner, &tariff).await.with_extra_devices,
        None,
        "докупленных больше нет"
    );
    let next = keep(&kit, owner, &buy(&tariff, 30)).await.unwrap();
    assert_eq!(billed(&next), (json!(24.9), Some(1)));
    kit.db.cleanup().await;
}

#[tokio::test]
async fn признак_ничего_не_меняет_там_где_сохранять_нечего() {
    let Some(kit) = app_kit().await else { return };
    let tariff = solo(&kit, "Одно устройство").await;
    let family = plan_for(&kit, "Три устройства", 3).await;
    let owner = client(&kit.services, 9_105).await;
    let subscription = held(&kit, owner, &tariff, 30, 2).await;
    let other = keep(&kit, owner, &buy(&family, 30)).await.unwrap();
    assert_eq!(billed(&other), (json!(24.9), Some(3)), "другой тариф");

    let single = client(&kit.services, 9_106).await;
    held(&kit, single, &tariff, 30, 0).await;
    let ordinary = keep(&kit, single, &buy(&tariff, 30)).await.unwrap();
    assert_eq!(billed(&ordinary), (json!(24.9), Some(1)));

    let newcomer = client(&kit.services, 9_107).await;
    let first = keep(&kit, newcomer, &buy(&tariff, 30)).await.unwrap();
    assert_eq!(billed(&first), (json!(24.9), Some(1)));
    settle(&kit, &first).await;
    let main = kit.services.app_api().main_of(newcomer).await.unwrap();
    let main = main.unwrap();
    assert_eq!((main.extra_devices, main.mirror.hwid_limit), (0, Some(1)));

    {
        let mut conn = kit.services.store().conn().await.unwrap();
        sqlx::query("UPDATE subscriptions SET kind = 'trial' WHERE id = $1")
            .bind(subscription.id.0)
            .execute(conn.conn())
            .await
            .unwrap();
    }
    assert_eq!(offered(&kit, owner, &tariff).await.with_extra_devices, None);
    let trial = keep(&kit, owner, &buy(&tariff, 30)).await.unwrap();
    assert_eq!(billed(&trial), (json!(24.9), Some(1)), "пробная подписка");

    let bad = |change: fn(&mut PaymentRequest)| {
        let mut request = buy(&tariff, 30);
        change(&mut request);
        request
    };
    for (request, expected) in [
        (bad(|r| r.tariff_id = String::new()), "invalid_request"),
        (bad(|r| r.tariff_id = "999".into()), "plan_not_found"),
        (
            bad(|r| r.price_option_id = "999".into()),
            "plan_option_not_found",
        ),
        (
            bad(|r| r.method = "balance".into()),
            "payment_method_unavailable",
        ),
    ] {
        assert_eq!(code(keep(&kit, single, &request).await), expected);
        assert_eq!(code(plain(&kit, single, &request).await), expected);
    }
    kit.db.cleanup().await;
}

#[tokio::test]
async fn устройства_которые_не_продаются_сохраняются_без_доплаты() {
    let Some(kit) = app_kit().await else { return };
    let tariff = standard(&kit.services).await;
    let owner = client(&kit.services, 9_108).await;
    let before = held(&kit, owner, &tariff, 30, 0).await;

    let many = give(&kit, &before, 4, 7).await;
    assert_eq!(
        extended(&offered(&kit, owner, &tariff).await),
        (4, Some(7), vec![(30, json!(4.97)), (90, json!(12.93))]),
        "в тарифе продаётся не больше двух, остальные бесплатно"
    );
    let paying = keep(&kit, owner, &buy(&tariff, 30)).await.unwrap();
    assert_eq!(billed(&paying), (json!(4.97), Some(7)));
    settle(&kit, &paying).await;
    let after = fresh(&kit, &many).await;
    assert_eq!((after.extra_devices, after.mirror.hwid_limit), (4, Some(7)));
    assert_eq!(hold(&kit, &many).await, None);

    sell_devices(&kit, false).await;
    assert_eq!(
        extended(&offered(&kit, owner, &tariff).await),
        (4, Some(7), vec![(30, json!(2.99)), (90, json!(6.99))]),
        "продажа доп. устройств выключена"
    );
    let paying = keep(&kit, owner, &buy(&tariff, 30)).await.unwrap();
    assert_eq!(billed(&paying), (json!(2.99), Some(7)));
    settle(&kit, &paying).await;
    let after = fresh(&kit, &many).await;
    assert_eq!((after.extra_devices, after.mirror.hwid_limit), (4, Some(7)));
    assert_eq!(hold(&kit, &many).await, None);
    sell_devices(&kit, true).await;

    let change = LimitsChange {
        devices: Some(10),
        ..LimitsChange::default()
    };
    kit.services
        .subscriptions()
        .change_limits(many.id, &change, Actor::System)
        .await
        .unwrap();
    let manual = fresh(&kit, &many).await;
    let shown = extended(&offered(&kit, owner, &tariff).await);
    assert_eq!(
        (shown.0, shown.1),
        (manual.extra_devices, Some(10)),
        "ручной лимит остаётся ручным"
    );
    let paying = keep(&kit, owner, &buy(&tariff, 30)).await.unwrap();
    assert_eq!(billed(&paying), (shown.2[0].1.clone(), Some(10)));
    settle(&kit, &paying).await;
    let after = fresh(&kit, &many).await;
    assert_eq!(
        (after.extra_devices, after.device_limit),
        (manual.extra_devices, manual.device_limit)
    );
    assert_eq!(after.mirror.hwid_limit, Some(10));
    kit.db.cleanup().await;
}

#[tokio::test]
async fn показанная_цена_равна_счёту_при_скидках_и_своей_цене_устройства() {
    let Some(kit) = app_kit().await else { return };
    let tariff = solo(&kit, "Одно устройство").await;
    let owner = client(&kit.services, 9_109).await;
    let subscription = held(&kit, owner, &tariff, 30, 2).await;
    let admin = admin(&kit).await;
    kit.services.set_remna(Some(kit.remna.clone()));

    let steps = ["как в тарифе", "своя цена", "личная скидка", "акция"];
    let mut seen = Vec::new();
    for step in steps {
        match step {
            "своя цена" => {
                let change = LimitsChange {
                    device_price: Some(Some(100)),
                    ..LimitsChange::default()
                };
                kit.services
                    .subscriptions()
                    .change_limits(subscription.id, &change, Actor::System)
                    .await
                    .unwrap();
            }
            "личная скидка" => {
                let input = DiscountInput {
                    percent: 10,
                    once: false,
                    tariff_ids: Vec::new(),
                    ends_at: None,
                    reason: None,
                    request_id: Uuid::new_v4(),
                    notify: false,
                };
                kit.services
                    .client_discounts()
                    .grant(owner, &input, admin)
                    .await
                    .unwrap();
            }
            "акция" => {
                let now = kit.services.now();
                let input = PromotionInput {
                    name: "Чёрная пятница".into(),
                    percent: 50,
                    tariff_ids: vec![tariff.id],
                    starts_at: now - Duration::hours(1),
                    ends_at: now + Duration::days(1),
                    enabled: true,
                };
                kit.services
                    .promotions()
                    .create(&input, admin)
                    .await
                    .unwrap();
            }
            _ => {}
        }
        let plan = offered(&kit, owner, &tariff).await;
        let (extra, limit, with) = extended(&plan);
        assert_eq!((extra, limit), (2, Some(3)), "{step}");
        for (index, days) in [30, 90].into_iter().enumerate() {
            let paying = keep(&kit, owner, &buy(&tariff, days)).await.unwrap();
            assert_eq!(billed(&paying), (with[index].1.clone(), Some(3)), "{step}");
            let paying = plain(&kit, owner, &buy(&tariff, days)).await.unwrap();
            let usual = &prices(&plan.options)[index].1;
            assert_eq!(billed(&paying), (usual.clone(), Some(1)), "{step}");
        }
        seen.push(with[0].1.as_f64().unwrap());
    }
    assert_eq!(seen[..2], [34.7, 26.9]);
    assert!(seen[2] < seen[1] && seen[3] < seen[2], "{seen:?}");
    kit.db.cleanup().await;
}

#[tokio::test]
async fn истёкшая_подписка_продлевается_вместе_с_докупленными() {
    let Some(kit) = app_kit().await else { return };
    let tariff = solo(&kit, "Одно устройство").await;
    let owner = client(&kit.services, 9_110).await;
    let subscription = held(&kit, owner, &tariff, 30, 2).await;
    let ended = panel_time(Utc::now() - Duration::days(3));
    expire_in(&kit, &subscription, ended, SubscriptionStatus::Expired).await;
    assert_eq!(
        extended(&offered(&kit, owner, &tariff).await),
        (2, Some(3), vec![(30, json!(34.7)), (90, json!(89.39))])
    );
    let paying = keep(&kit, owner, &buy(&tariff, 30)).await.unwrap();
    assert_eq!(billed(&paying), (json!(34.7), Some(3)));
    settle(&kit, &paying).await;
    let after = fresh(&kit, &subscription).await;
    assert_eq!((after.extra_devices, after.mirror.hwid_limit), (2, Some(3)));
    let left = after.mirror.expire_at.unwrap() - Utc::now();
    assert!(
        (left - Duration::days(30)).num_minutes().abs() <= 1,
        "{left}"
    );
    kit.db.cleanup().await;
}

#[tokio::test]
async fn сохраняются_устройства_той_подписки_которую_продлевает_оплата() {
    let Some(kit) = app_kit().await else { return };
    let tariff = solo(&kit, "Одно устройство").await;
    let other = solo(&kit, "Другая категория").await;
    several(&kit, true).await;
    let owner = client(&kit.services, 9_111).await;
    let first = held(&kit, owner, &tariff, 90, 2).await;
    let second = held(&kit, owner, &other, 30, 1).await;
    assert_ne!(first.id, second.id);

    let bought = |plan: AppPlan| plan.with_extra_devices.map(|with| with.extra_devices);
    let seen = async |viewer: Viewer| {
        (
            bought(offered(&kit, viewer, &tariff).await),
            bought(offered(&kit, viewer, &other).await),
        )
    };
    assert_eq!(seen(owner.into()).await, (Some(2), None), "основная");
    assert_eq!(seen(by_key(owner, &first)).await, (Some(2), None));
    assert_eq!(seen(by_key(owner, &second)).await, (None, Some(1)));

    let paying = keep(&kit, owner, &buy(&tariff, 30)).await.unwrap();
    assert_eq!(billed(&paying), (json!(34.7), Some(3)));
    settle(&kit, &paying).await;
    let key = by_key(owner, &second);
    let paying = keep(&kit, key, &buy(&other, 30)).await.unwrap();
    assert_eq!(billed(&paying), (json!(29.8), Some(2)));
    settle(&kit, &paying).await;
    let after = (fresh(&kit, &first).await, fresh(&kit, &second).await);
    assert_eq!((after.0.extra_devices, after.1.extra_devices), (2, 1));
    assert_eq!(added_days(&first, &after.0), 30.0);
    assert_eq!(added_days(&second, &after.1), 30.0);

    several(&kit, false).await;
    assert_eq!(
        seen(owner.into()).await,
        (Some(2), Some(1)),
        "у каждой категории своя подписка"
    );
    assert_eq!(seen(by_key(owner, &first)).await, (Some(2), None));
    several(&kit, true).await;
    let newer = held(&kit, owner, &tariff, 30, 0).await;
    assert_ne!(newer.id, first.id);
    several(&kit, false).await;
    assert_eq!(
        seen(owner.into()).await,
        (None, Some(1)),
        "оплата продлит новую подписку, у неё докупленных нет"
    );
    let paying = keep(&kit, owner, &buy(&tariff, 30)).await.unwrap();
    assert_eq!(billed(&paying), (json!(24.9), Some(1)));
    settle(&kit, &paying).await;
    assert_eq!(added_days(&newer, &fresh(&kit, &newer).await), 30.0);

    assert_eq!(seen(by_key(owner, &first)).await, (Some(2), None));
    let key = by_key(owner, &first);
    let paying = keep(&kit, key, &buy(&tariff, 30)).await.unwrap();
    assert_eq!(billed(&paying), (json!(34.7), Some(3)));
    settle(&kit, &paying).await;
    let last = fresh(&kit, &first).await;
    assert_eq!((last.extra_devices, last.mirror.hwid_limit), (2, Some(3)));
    assert_eq!(added_days(&after.0, &last), 30.0, "по ключу — его подписка");
    kit.db.cleanup().await;
}

#[tokio::test]
async fn гостю_с_докупленными_нужен_кабинет() {
    let Some(kit) = app_kit().await else { return };
    let tariff = solo(&kit, "Одно устройство").await;
    let guest = enter(&kit, DEVICE, IP).await;
    let owner = guest.login.principal.client_id;
    let paying = keep(&kit, owner, &buy(&tariff, 30)).await.unwrap();
    assert_eq!(billed(&paying), (json!(24.9), Some(1)));
    settle(&kit, &paying).await;
    let main = kit.services.app_api().main_of(owner).await.unwrap();
    give(&kit, &main.unwrap(), 2, 3).await;
    let shown = kit.services.app_api().plans(owner).await.unwrap();
    assert_eq!(shown.user_type, UserType::Guest);
    assert_eq!(
        extended(&plan_of(&shown, &tariff)),
        (2, Some(3), vec![(30, json!(34.7)), (90, json!(89.39))])
    );
    let refusal = refused(keep(&kit, owner, &buy(&tariff, 30)).await);
    assert_eq!(
        (refusal.status, refusal.code.as_ref()),
        (403, "account_required")
    );
    let paying = plain(&kit, owner, &buy(&tariff, 30)).await.unwrap();
    assert_eq!(billed(&paying), (json!(24.9), Some(1)));
    kit.db.cleanup().await;
}

#[tokio::test]
async fn при_автопродлении_платёжной_системы_сохранить_докупленные_нельзя() {
    let Some(kit) = app_kit().await else { return };
    let tariff = solo(&kit, "Одно устройство").await;
    let owner = client(&kit.services, 9_112).await;
    let subscription = held(&kit, owner, &tariff, 30, 2).await;
    sqlx::query(
        "INSERT INTO provider_subscriptions (provider, external_id, client_id, subscription_id, days, \
         offer_id, periodicity, every_text, name, amount_minor, currency, email, status) \
         VALUES ('lava', 'c-9112', $1, $2, 30, '', 'MONTHLY', 'каждый месяц', 'Одно устройство', 2490, \
         'USD', 'buyer@example.com', 'active')",
    )
    .bind(owner.0)
    .bind(subscription.id.0)
    .execute(kit.services.store().pool())
    .await
    .unwrap();
    let orders = count(&kit, "orders").await;
    let refusal = refused(keep(&kit, owner, &buy(&tariff, 30)).await);
    assert_eq!(
        (refusal.status, refusal.code.as_ref()),
        (400, "renewal_devices")
    );
    assert!(
        refusal.message.contains("отключите автопродление"),
        "{}",
        refusal.message
    );
    assert_eq!(count(&kit, "orders").await, orders, "счёт не выставлен");
    let paying = plain(&kit, owner, &buy(&tariff, 30)).await.unwrap();
    assert_eq!(billed(&paying), (json!(24.9), Some(1)));
    kit.db.cleanup().await;
}
