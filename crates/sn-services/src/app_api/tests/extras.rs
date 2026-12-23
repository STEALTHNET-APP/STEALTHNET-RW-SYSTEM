use super::page::{IP, close, fresh, link, payment, provision_with, several, vanish};
use super::*;
use sn_domain::settings::RenewalScope;
use sn_domain::subscription::SubscriptionStatus;
use sn_domain::tariff::{ExtraDevices, TrafficAddon, TrafficPack};
use sn_domain::traffic::{GIB, TrafficReset};

const SBP: &str = "testpay:sbp";

async fn extras_kit() -> Option<Kit> {
    let kit = app_kit().await?;
    configure(
        &kit,
        serde_json::json!({ "key_topup": true, "key_items": true }),
    )
    .await;
    Some(kit)
}

async fn limited(kit: &Kit, name: &str) -> Tariff {
    let category = category(&kit.services, name).await;
    let price = |usd| CurrencyPrices {
        usd: Some(usd),
        rub: None,
    };
    let pack = |gb, usd| TrafficPack {
        gb,
        prices: price(usd),
        stars: None,
    };
    let mut conn = kit.services.store().conn().await.unwrap();
    conn.tariffs()
        .create(&NewTariff {
            traffic_addon: Some(TrafficAddon {
                packs: vec![pack(50, 600), pack(10, 150)],
                ..TrafficAddon::default()
            }),
            category_id: category,
            name: name.into(),
            description: None,
            on_sale: true,
            sort: 0,
            devices: DevicePolicy {
                included: 1,
                extra: Some(ExtraDevices {
                    max: 2,
                    monthly: price(300),
                    monthly_stars: None,
                    offer_new: true,
                }),
            },
            traffic: TrafficPolicy {
                limit_bytes: Some(100 * GIB),
                reset: TrafficReset::NoReset,
            },
            squads: vec![squad(1)],
            external_squad: None,
            periods: vec![NewPeriod {
                id: None,
                traffic_limit_bytes: None,
                days: 30,
                prices: price(299),
                stars: None,
                sort: 0,
                active: true,
            }],
        })
        .await
        .unwrap()
}

async fn topup(kit: &Kit, key: &str, amount: &str, method: &str) -> AppResult<PageInvoice> {
    let app = kit.services.app_api();
    Box::pin(app.page_topup(key, amount, method, &meta(IP))).await
}

async fn items(kit: &Kit, key: &str) -> AppResult<PageItems> {
    kit.services.app_api().page_items(key, &meta(IP)).await
}

async fn item(kit: &Kit, key: &str, id: &str) -> AppResult<PageInvoice> {
    let app = kit.services.app_api();
    Box::pin(app.page_item(key, id, SBP, &meta(IP))).await
}

fn json(value: impl serde::Serialize) -> serde_json::Value {
    serde_json::to_value(value).unwrap()
}

fn keys_of(value: &serde_json::Value) -> Vec<&str> {
    value
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect()
}

#[tokio::test]
async fn пополнение_и_опции_открывает_каждый_свой_выключатель() {
    let Some(kit) = app_kit().await else { return };
    let plan = limited(&kit, "Сто гигабайт").await;
    let owner = client(&kit.services, 8_301).await;
    let held = provision(&kit, owner, &plan, 30).await;
    let key = link(&held);
    let app = kit.services.app_api();
    for (config, topup_open, items_open) in [
        (serde_json::json!({}), false, false),
        (
            serde_json::json!({ "key_page": true, "key_login": true }),
            false,
            false,
        ),
        (serde_json::json!({ "key_topup": true }), true, false),
        (serde_json::json!({ "key_items": true }), false, true),
    ] {
        configure(&kit, config.clone()).await;
        let shown = app.page_topup_options(&key, &meta(IP)).await;
        let paid = topup(&kit, &key, "5", SBP).await;
        if topup_open {
            shown.unwrap();
            paid.unwrap();
        } else {
            assert_eq!(code(shown), "key_topup_disabled", "{config}");
            assert_eq!(code(paid), "key_topup_disabled", "{config}");
        }
        let shown = items(&kit, &key).await;
        let paid = item(&kit, &key, "traffic:10").await;
        if items_open {
            shown.unwrap();
            paid.unwrap();
        } else {
            assert_eq!(code(shown), "key_items_disabled", "{config}");
            assert_eq!(code(paid), "key_items_disabled", "{config}");
        }
    }
    assert_eq!(
        code(app.page_plans(&key, &meta(IP)).await),
        "key_page_disabled",
        "продление остаётся под своим выключателем"
    );
    kit.services
        .modules()
        .set_enabled(kit.services.store(), ModuleId::Options, false, None)
        .await
        .unwrap();
    assert_eq!(code(items(&kit, &key).await), "key_items_disabled");
    kit.db.cleanup().await;
}

#[tokio::test]
async fn пополнение_зачисляется_владельцу_и_не_раскрывает_баланс() {
    let Some(kit) = extras_kit().await else {
        return;
    };
    let plan = limited(&kit, "Сто гигабайт").await;
    several(&kit, RenewalScope::Any).await;
    let owner = client(&kit.services, 8_311).await;
    let held = provision(&kit, owner, &plan, 30).await;
    let second = provision(&kit, owner, &limited(&kit, "Другая").await, 30).await;
    let stranger = client(&kit.services, 8_312).await;
    let foreign = provision(&kit, stranger, &plan, 30).await;
    credit(&kit.services, owner, 77_731).await;
    let had = balance(&kit.services, owner).await;
    let key = link(&held);

    let app = kit.services.app_api();
    let options = json(app.page_topup_options(&key, &meta(IP)).await.unwrap());
    assert_eq!(
        keys_of(&options),
        [
            "amounts",
            "currency",
            "max_amount",
            "min_amount",
            "payment_methods"
        ],
        "баланса в ответе нет"
    );
    let limits = kit.services.settings().topup_limits();
    assert_eq!(options["min_amount"], json(units(limits.min.into())));
    assert_eq!(options["max_amount"], json(units(limits.max.into())));
    let ids: Vec<&str> = options["payment_methods"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["id"].as_str().unwrap())
        .collect();
    assert!(ids.contains(&SBP), "{ids:?}");
    assert!(!ids.contains(&"balance"), "{ids:?}");

    let paying = topup(&kit, &key, "12,50", SBP).await.unwrap();
    let id = paying.payment_id.unwrap();
    assert_eq!(json(&paying.amount), serde_json::json!(12.5));
    assert_eq!(
        paying.payment_url.as_deref(),
        Some(format!("{PUBLIC_URL}/api/pay/{id}").as_str())
    );
    let invoice = kit.pay.invoices.lock().unwrap().last().unwrap().clone();
    assert!(!invoice.save_payment_method);
    assert!(
        invoice
            .return_url
            .as_deref()
            .unwrap()
            .contains(PAGE_RETURN_PATH)
    );
    assert_eq!(balance(&kit.services, owner).await, had);

    for (other, whose) in [
        (link(&second), "другая подписка того же клиента"),
        (link(&foreign), "подписка чужого клиента"),
    ] {
        let refusal = refused(payment(&kit, &other, id).await);
        assert_eq!(
            (refusal.status, refusal.code.as_ref()),
            (404, "not_found"),
            "{whose}"
        );
    }
    let own = {
        let checkout = kit.services.checkout();
        let amount = sn_domain::money::Money::new(500, kit.services.settings().currency);
        match Box::pin(checkout.topup(owner, amount, TEST_PAY, Some("sbp"), Channel::Cabinet))
            .await
            .unwrap()
        {
            CheckoutResult::Redirect { payment_id, .. } => payment_id,
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(
        code(payment(&kit, &key, own).await),
        "not_found",
        "пополнение из кабинета по ссылке не видно"
    );
    let mine = topup(&kit, &key, "5", SBP).await.unwrap();
    assert_ne!(mine.payment_id, Some(own), "счёт из кабинета не отдаём");

    mark_paid(&kit, id).await;
    assert_eq!(balance(&kit.services, owner).await, had + 1_250);
    let paid = payment(&kit, &key, id).await.unwrap();
    assert_eq!(
        (paid.payment.status, paid.payment.delivered),
        ("paid", true)
    );
    assert_eq!(paid.payment.tariff_id, None);
    assert_eq!(paid.subscription.expires_at, held.mirror.expire_at);
    assert!(!json(&paid).to_string().contains("balance"));
    let back = app
        .page_return(Some(&paying.order_id.to_string()))
        .await
        .unwrap();
    assert_eq!(
        (back.status, back.paid_for),
        (ReturnStatus::Success, PaidFor::TopUp)
    );
    let saved = order_by_public_id(&kit.services, paying.order_id).await;
    assert_eq!(saved.subscription_id, None, "заказ пополнения обычный");
    kit.db.cleanup().await;
}

#[tokio::test]
async fn пополнение_проверяет_сумму_и_способ() {
    let Some(kit) = extras_kit().await else {
        return;
    };
    let plan = limited(&kit, "Сто гигабайт").await;
    let owner = client(&kit.services, 8_321).await;
    let key = link(&provision(&kit, owner, &plan, 30).await);
    let orders = count(&kit, "orders").await;
    for wrong in ["", "много", "-5", "5.001", "1e3"] {
        assert_eq!(
            code(topup(&kit, &key, wrong, SBP).await),
            "invalid_request",
            "{wrong}"
        );
    }
    for wrong in ["0", "0.01", "99999999"] {
        let refusal = refused(topup(&kit, &key, wrong, SBP).await);
        assert_eq!(
            (refusal.status, refusal.code.as_ref()),
            (400, "topup_amount_out_of_range"),
            "{wrong}"
        );
        assert!(refusal.extra.contains_key("min_amount"));
        assert!(refusal.extra.contains_key("max_amount"));
    }
    for wrong in [
        "balance",
        "stars",
        "нет такого",
        "testpay:recurring",
        "testpay:loan",
    ] {
        assert_eq!(
            code(topup(&kit, &key, "5", wrong).await),
            "payment_method_unavailable",
            "{wrong}"
        );
    }
    *kit.pay.wants_email.lock().unwrap() = true;
    let app = kit.services.app_api();
    let ways = app.page_topup_options(&key, &meta(IP)).await.unwrap();
    assert!(
        ways.payment_methods
            .iter()
            .all(|way| way.method.provider != TEST_PAY && !way.method.needs_email)
    );
    let shown = items(&kit, &key).await.unwrap();
    assert!(
        shown
            .payment_methods
            .iter()
            .all(|method| method.provider != TEST_PAY)
    );
    assert_eq!(
        code(topup(&kit, &key, "5", SBP).await),
        "payment_method_unavailable"
    );
    assert_eq!(
        code(item(&kit, &key, "traffic:10").await),
        "payment_method_unavailable"
    );
    assert_eq!(count(&kit, "orders").await, orders);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn опции_достаются_подписке_из_ссылки() {
    let Some(kit) = extras_kit().await else {
        return;
    };
    let plan = limited(&kit, "Сто гигабайт").await;
    let other = limited(&kit, "Другая").await;
    several(&kit, RenewalScope::Any).await;
    let owner = client(&kit.services, 8_331).await;
    let first = provision(&kit, owner, &plan, 30).await;
    let second = provision(&kit, owner, &other, 30).await;
    credit(&kit.services, owner, 50_000).await;
    let had = balance(&kit.services, owner).await;
    let key = link(&first);

    let shown = items(&kit, &key).await.unwrap();
    let packs: Vec<(&str, u32, serde_json::Value)> = shown
        .traffic
        .options
        .iter()
        .map(|o| (o.id.as_str(), o.gb, json(&o.price)))
        .collect();
    assert_eq!(
        packs,
        [
            ("traffic:10", 10, serde_json::json!(1.5)),
            ("traffic:50", 50, serde_json::json!(6))
        ]
    );
    assert!(shown.traffic.available && shown.devices.available);
    assert_eq!(shown.traffic.leftover, Some("burn"));
    assert_eq!(shown.devices.max_count, 2);
    assert_eq!(shown.devices.days, Some(30));
    let devices: Vec<(&str, u32, serde_json::Value)> = shown
        .devices
        .options
        .iter()
        .map(|o| (o.id.as_str(), o.count, json(&o.price)))
        .collect();
    assert_eq!(
        devices,
        [
            ("devices:1", 1, serde_json::json!(3)),
            ("devices:2", 2, serde_json::json!(6))
        ]
    );
    let whole = json(&shown);
    assert_eq!(
        keys_of(&whole),
        [
            "currency",
            "devices",
            "payment_methods",
            "subscription",
            "traffic"
        ]
    );
    assert!(!whole.to_string().contains("Другая"));

    for (id, amount) in [("traffic:10", 1.5), ("devices:1", 3.0)] {
        let paying = item(&kit, &key, id).await.unwrap();
        let payment_id = paying.payment_id.unwrap();
        assert_eq!(paying.item_id.as_deref(), Some(id));
        assert_eq!(paying.amount.as_f64(), Some(amount));
        let order = order_by_public_id(&kit.services, paying.order_id).await;
        assert_eq!(order.subscription_id, Some(first.id));
        let invoice = kit.pay.invoices.lock().unwrap().last().unwrap().clone();
        assert!(!invoice.save_payment_method);
        assert_eq!(
            code(payment(&kit, &link(&second), payment_id).await),
            "not_found"
        );
        mark_paid(&kit, payment_id).await;
        deliver(&kit, paying.order_id).await;
        let paid = payment(&kit, &key, payment_id).await.unwrap();
        assert_eq!(
            (paid.payment.status, paid.payment.delivered),
            ("paid", true)
        );
    }
    let after = fresh(&kit, &first).await;
    assert_eq!(after.mirror.traffic_limit_bytes, Some(110 * GIB));
    assert_eq!((after.extra_devices, after.mirror.hwid_limit), (1, Some(2)));
    let untouched = fresh(&kit, &second).await;
    assert_eq!(untouched.mirror.traffic_limit_bytes, Some(100 * GIB));
    assert_eq!(
        (untouched.extra_devices, untouched.mirror.hwid_limit),
        (0, Some(1))
    );
    assert_eq!(balance(&kit.services, owner).await, had, "баланс не тронут");
    kit.db.cleanup().await;
}

#[tokio::test]
async fn лишние_устройства_и_чужие_пакеты_не_продаются() {
    let Some(kit) = extras_kit().await else {
        return;
    };
    let plan = limited(&kit, "Сто гигабайт").await;
    let owner = client(&kit.services, 8_341).await;
    let held = provision_with(&kit, owner, &plan, 30, 1).await;
    let key = link(&held);
    let shown = items(&kit, &key).await.unwrap();
    assert_eq!(shown.devices.max_count, 1);
    assert_eq!(shown.devices.options.len(), 1);
    let orders = count(&kit, "orders").await;
    for (id, status, expected) in [
        ("devices:2", 409, "options_too_many"),
        ("devices:0", 404, "item_not_found"),
        ("devices:-1", 404, "item_not_found"),
        ("devices:4294967296", 404, "item_not_found"),
        ("traffic:11", 409, "options_no_pack"),
        ("traffic", 404, "item_not_found"),
        ("gift:1", 404, "item_not_found"),
    ] {
        let refusal = refused(item(&kit, &key, id).await);
        assert_eq!(
            (refusal.status, refusal.code.as_ref()),
            (status, expected),
            "{id}"
        );
    }
    assert_eq!(count(&kit, "orders").await, orders);

    let paying = item(&kit, &key, "devices:1").await.unwrap();
    mark_paid(&kit, paying.payment_id.unwrap()).await;
    kit.remna
        .fail_on("update_user", sn_remnawave::fake::Fault::Unavailable);
    let order = order_by_public_id(&kit.services, paying.order_id).await;
    let _ = kit.services.fulfillment().run(order.id).await;
    let waiting = items(&kit, &key).await.unwrap();
    assert!(
        !waiting.devices.available,
        "оплаченное, но не выданное уже занимает место"
    );
    assert_eq!(fresh(&kit, &held).await.extra_devices, 1);
    deliver(&kit, paying.order_id).await;
    let full = items(&kit, &key).await.unwrap();
    assert_eq!(
        full.devices.reason.as_ref().map(|r| r.error.as_str()),
        Some("options_too_many")
    );
    assert!(full.devices.options.is_empty());
    assert!(full.traffic.available);
    assert_eq!(
        code(item(&kit, &key, "devices:1").await),
        "options_too_many"
    );

    let endless = plan_for(&kit, "Без лимита", 3).await;
    let another = client(&kit.services, 8_342).await;
    let endless = provision(&kit, another, &endless, 30).await;
    let shown = items(&kit, &link(&endless)).await.unwrap();
    let why = |reason: Option<PageReason>| reason.unwrap().error;
    assert_eq!(why(shown.traffic.reason), "options_traffic_unlimited");
    assert_eq!(why(shown.devices.reason), "options_not_sold");
    assert!(shown.payment_methods.is_empty());
    kit.db.cleanup().await;
}

#[tokio::test]
async fn повторный_запрос_возвращает_тот_же_счёт() {
    let Some(kit) = extras_kit().await else {
        return;
    };
    let plan = limited(&kit, "Сто гигабайт").await;
    let owner = client(&kit.services, 8_351).await;
    let key = link(&provision(&kit, owner, &plan, 30).await);
    let orders = count(&kit, "orders").await;

    let first = topup(&kit, &key, "5", SBP).await.unwrap();
    assert_eq!(topup(&kit, &key, "5.00", SBP).await.unwrap(), first);
    let (a, b, c) = tokio::join!(
        item(&kit, &key, "traffic:10"),
        item(&kit, &key, "traffic:10"),
        item(&kit, &key, "traffic:10")
    );
    let pack = a.unwrap();
    assert_eq!(b.unwrap(), pack);
    assert_eq!(c.unwrap(), pack);
    assert_eq!(count(&kit, "orders").await, orders + 2);
    assert_eq!(kit.pay.invoices.lock().unwrap().len(), 2);

    for (amount, method) in [("6", SBP), ("5", "testpay:card")] {
        let other = topup(&kit, &key, amount, method).await.unwrap();
        assert_ne!(other.payment_id, first.payment_id, "{amount} {method}");
    }
    mark_paid(&kit, first.payment_id.unwrap()).await;
    let next = topup(&kit, &key, "5", SBP).await.unwrap();
    assert_ne!(
        next.payment_id, first.payment_id,
        "после оплаты можно ещё раз"
    );
    {
        let mut conn = kit.services.store().conn().await.unwrap();
        sqlx::query("UPDATE payments SET expires_at = $2 WHERE public_id = $1")
            .bind(next.payment_id)
            .bind(kit.services.now() + Duration::seconds(30))
            .execute(conn.conn())
            .await
            .unwrap();
    }
    let fresh = topup(&kit, &key, "5", SBP).await.unwrap();
    assert_ne!(
        fresh.payment_id, next.payment_id,
        "счёт на исходе не отдаём"
    );

    *kit.pay.fail_invoice.lock().unwrap() = true;
    assert_eq!(
        code(topup(&kit, &key, "7", SBP).await),
        "payment_provider_error"
    );
    *kit.pay.fail_invoice.lock().unwrap() = false;
    topup(&kit, &key, "7", SBP).await.unwrap();
    kit.db.cleanup().await;
}

#[tokio::test]
async fn счета_со_страницы_ограничены_по_подписке() {
    let Some(kit) = extras_kit().await else {
        return;
    };
    let plan = limited(&kit, "Сто гигабайт").await;
    let owner = client(&kit.services, 8_361).await;
    let key = link(&provision(&kit, owner, &plan, 30).await);
    let other = client(&kit.services, 8_362).await;
    let another = link(&provision(&kit, other, &plan, 30).await);
    let limit = crate::limits::rules::APP_PAGE_INVOICE.limit;
    for _ in 0..limit {
        topup(&kit, &key, "5", SBP).await.unwrap();
    }
    for refusal in [
        refused(topup(&kit, &key, "5", SBP).await),
        refused(item(&kit, &key, "traffic:10").await),
    ] {
        assert_eq!(
            (refusal.status, refusal.code.as_ref()),
            (429, "rate_limited")
        );
        assert!(refusal.extra.contains_key("retry_after"));
    }
    items(&kit, &key).await.unwrap();
    topup(&kit, &another, "5", SBP).await.unwrap();
    kit.db.cleanup().await;
}

#[tokio::test]
async fn истёкшая_отключённая_и_закрытая_подписка() {
    let Some(kit) = extras_kit().await else {
        return;
    };
    let plan = limited(&kit, "Сто гигабайт").await;
    let owner = client(&kit.services, 8_371).await;
    let held = provision(&kit, owner, &plan, 30).await;
    let key = link(&held);
    let ended = kit.services.now() - Duration::days(2);
    expire_in(&kit, &held, ended, SubscriptionStatus::Expired).await;
    let shown = items(&kit, &key).await.unwrap();
    assert_eq!(shown.subscription.status, "expired");
    for reason in [shown.traffic.reason, shown.devices.reason] {
        assert_eq!(reason.unwrap().error, "options_subscription_ended");
    }
    for id in ["traffic:10", "devices:1"] {
        assert_eq!(
            code(item(&kit, &key, id).await),
            "options_subscription_ended"
        );
    }
    topup(&kit, &key, "5", SBP).await.unwrap();

    let later = kit.services.now() + Duration::days(9);
    expire_in(&kit, &held, later, SubscriptionStatus::Disabled).await;
    let refusal = refused(topup(&kit, &key, "5", SBP).await);
    assert_eq!(
        (refusal.status, refusal.code.as_ref()),
        (400, "subscription_disabled")
    );
    assert_eq!(
        code(item(&kit, &key, "traffic:10").await),
        "options_subscription_blocked"
    );

    expire_in(&kit, &held, later, SubscriptionStatus::Active).await;
    vanish(&kit, &held).await;
    let shown = items(&kit, &key).await.unwrap();
    assert!(
        !shown.traffic.available && !shown.devices.available,
        "{shown:?}"
    );
    for reason in [shown.traffic.reason, shown.devices.reason] {
        assert_eq!(reason.unwrap().error, "options_no_subscription");
    }
    assert_eq!(
        code(item(&kit, &key, "traffic:10").await),
        "options_no_subscription"
    );

    close(&kit, &held).await;
    assert_eq!(code(items(&kit, &key).await), "subscription_closed");
    assert_eq!(
        code(topup(&kit, &key, "5", SBP).await),
        "subscription_closed"
    );
    provision(&kit, owner, &plan, 30).await;
    assert_eq!(code(items(&kit, &key).await), "key_outdated");
    assert_eq!(code(topup(&kit, &key, "5", SBP).await), "key_outdated");
    let by = Actor::Admin(admin(&kit).await);
    kit.services.set_remna(Some(kit.remna.clone()));
    let open = {
        let mut conn = kit.services.store().conn().await.unwrap();
        conn.subscriptions().by_client(owner).await.unwrap()
    };
    let open = open.iter().find(|s| s.ended_at.is_none()).unwrap();
    kit.services.clients().block(owner, None, by).await.unwrap();
    assert_eq!(code(topup(&kit, &link(open), "5", SBP).await), "blocked");
    assert_eq!(code(items(&kit, &link(open)).await), "blocked");
    kit.db.cleanup().await;
}

#[tokio::test]
async fn гостю_приложения_баланс_и_устройства_по_ссылке_закрыты() {
    let Some(kit) = extras_kit().await else {
        return;
    };
    let guest = enter(&kit, DEVICE, IP).await;
    let owner = guest.login.principal.client_id;
    let app = kit.services.app_api();
    let trial = app.main_of(owner).await.unwrap().unwrap();
    assert_eq!(
        code(topup(&kit, &link(&trial), "5", SBP).await),
        "account_required"
    );
    let plan = limited(&kit, "Сто гигабайт").await;
    let paying = Box::pin(app.pay(owner, &buy(&plan, 30), None))
        .await
        .unwrap();
    mark_paid(&kit, paying.payment_id.unwrap()).await;
    deliver(&kit, paying.order_id).await;
    let key = link(&app.main_of(owner).await.unwrap().unwrap());
    let shown = items(&kit, &key).await.unwrap();
    assert!(shown.traffic.available);
    assert_eq!(shown.devices.reason.unwrap().error, "account_required");
    assert_eq!(
        code(item(&kit, &key, "devices:1").await),
        "account_required"
    );
    item(&kit, &key, "traffic:10").await.unwrap();
    kit.db.cleanup().await;
}

#[tokio::test]
async fn способ_с_телефоном_не_подходит_для_пополнения_и_опций() {
    let Some(kit) = extras_kit().await else {
        return;
    };
    let plan = limited(&kit, "Сто гигабайт").await;
    let owner = client(&kit.services, 8_391).await;
    let key = link(&provision(&kit, owner, &plan, 30).await);
    crate::checkout::phone_tests::offer_loan(&kit).await;
    let app = kit.services.app_api();
    let from = meta(IP);
    let ways = app.page_topup_options(&key, &from).await.unwrap();
    let ways: Vec<_> = ways.payment_methods.iter().map(|w| &w.method.id).collect();
    assert_eq!(ways, ["cryptopay", "testpay:card"]);
    let shown = app.page_items(&key, &from).await.unwrap();
    let methods: Vec<_> = shown.payment_methods.iter().map(|m| &m.id).collect();
    assert_eq!(methods, ["cryptopay", "testpay:card"]);
    let orders = count(&kit, "orders").await;
    assert_eq!(
        code(topup(&kit, &key, "5", "testpay:loan").await),
        "payment_method_unavailable"
    );
    assert_eq!(
        code(Box::pin(app.page_item(&key, "traffic:10", "testpay:loan", &from)).await),
        "payment_method_unavailable"
    );
    assert_eq!(count(&kit, "orders").await, orders);
    kit.db.cleanup().await;
}
