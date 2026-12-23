use super::*;
use sn_domain::ids::{RemnaUserId, TariffId};
use sn_remnawave::fake::FakeRemnawave;
use sn_services::bot_content::{CONTENT_KEY, ContentUpdate};

const PROMPT: &str = "Скидку применим при оплате";
const ADDED: &str = "Добавили 7\u{a0}дней к подписке.";

async fn tariff(db: &TestDb) -> sn_domain::tariff::Tariff {
    let mut tx = db.store.begin().await.unwrap();
    let category = tx
        .tariffs()
        .create_category(&NewCategory {
            name: "Основные".into(),
            sort: 0,
            visible: true,
        })
        .await
        .unwrap();
    let tariff = tx
        .tariffs()
        .create(&NewTariff {
            traffic_addon: None,
            category_id: category.id,
            name: "Стандарт".into(),
            description: None,
            on_sale: true,
            sort: 0,
            devices: DevicePolicy {
                included: 2,
                extra: None,
            },
            traffic: TrafficPolicy::UNLIMITED,
            squads: vec![sn_domain::ids::SquadId(uuid::Uuid::from_u128(1))],
            external_squad: None,
            periods: vec![NewPeriod {
                id: None,
                traffic_limit_bytes: None,
                days: 30,
                prices: CurrencyPrices {
                    usd: Some(299),
                    rub: Some(29_900),
                },
                stars: Some(Stars(150)),
                sort: 0,
                active: true,
            }],
        })
        .await
        .unwrap();
    tx.commit().await.unwrap();
    tariff
}

async fn subscription(
    db: &TestDb,
    fake: &FakeRemnawave,
    client: ClientId,
    tariff: TariffId,
    user: i64,
) -> (i64, RemnaUserId) {
    let user = sn_remnawave::fake::sample_user(user, &format!("sn_promo_days_{user}"));
    fake.insert_user(user.clone());
    let mut tx = db.store.begin().await.unwrap();
    let subscription = tx
        .subscriptions()
        .create(&sn_store::NewSubscription {
            client_id: client,
            tariff_id: Some(tariff),
            kind: sn_domain::subscription::SubscriptionKind::Paid,
            extra_devices: 0,
            autorenew: sn_domain::subscription::AutoRenewState::default(),
        })
        .await
        .unwrap();
    tx.subscriptions()
        .link_remna(
            subscription.id,
            &sn_domain::subscription::RemnaLink {
                user_id: user.id,
                username: user.username.clone(),
                short_uuid: Some(user.short_uuid.clone()),
            },
        )
        .await
        .unwrap();
    tx.subscriptions()
        .apply_mirror(subscription.id, &user.mirror(Some(1), chrono::Utc::now()))
        .await
        .unwrap();
    tx.commit().await.unwrap();
    (subscription.id.0, user.id)
}

async fn promo(services: &Services, code: &str, value: NewPromoValue) {
    sn_modules::catalog::promo::create(
        &services.module_context(),
        &NewPromo {
            code: code.into(),
            value,
            max_uses: None,
            per_client: 1,
            valid_from: None,
            valid_until: None,
            first_purchase_only: false,
            tariff_ids: Vec::new(),
            note: None,
            first_tariff_id: None,
            scope: Default::default(),
            others_only: false,
        },
        None,
    )
    .await
    .unwrap();
}

async fn week(services: &Services) {
    promo(services, "WEEK7", NewPromoValue::Days { days: 7 }).await;
}

fn expire(fake: &FakeRemnawave, user: RemnaUserId) -> chrono::DateTime<chrono::Utc> {
    fake.user(user).unwrap().expire_at
}

async fn shown(server: &MockServer) -> Vec<String> {
    sent(server)
        .await
        .iter()
        .filter_map(|b| b["text"].as_str().map(str::to_string))
        .collect()
}

async fn to_promo(ctx: &BotCtx, server: &MockServer, chat: i64, first: i64, tariff: TariffId) {
    handle_update(ctx, callback_update(first, chat, &format!("t:{tariff}"))).await;
    let summary = last_text(server).await;
    assert!(summary.contains("К оплате: <b>$2.99</b>"), "{summary}");
    assert!(last_buttons(server).await.contains(&"promo".to_string()));
    handle_update(ctx, callback_update(first + 1, chat, "promo")).await;
    assert_eq!(last_text(server).await, "Введите промокод:");
}

#[tokio::test]
async fn код_на_дни_при_оплате_добавляет_дни_без_второго_ввода() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    let fake = Arc::new(FakeRemnawave::new());
    services.set_remna(Some(fake.clone()));
    let tariff = tariff(&db).await;
    week(&services).await;
    handle_update(&ctx, text_update(1, 811, "/start")).await;
    let client = client_of(&services, 811).await.unwrap();
    let (sub, user) = subscription(&db, &fake, client.id, tariff.id, 811).await;
    let before = expire(&fake, user);
    handle_update(&ctx, callback_update(2, 811, "buy")).await;
    to_promo(&ctx, &server, 811, 3, tariff.id).await;
    let cart = Session::load(&services, 811).await.unwrap().cart.unwrap();
    assert_eq!(cart.subscription_id.map(|id| id.0), Some(sub));
    assert_eq!(
        Session::load(&services, 811).await.unwrap().awaiting,
        Some(Awaiting::PromoForCart)
    );
    handle_update(&ctx, text_update(5, 811, " week7 ")).await;
    assert_eq!(last_text(&server).await, ADDED);
    assert_eq!(
        last_buttons(&server).await,
        vec!["sum".to_string(), format!("sub:{sub}"), "m".to_string()]
    );
    assert_eq!(last_labels(&server).await[0], "Вернуться к оплате");
    assert_eq!(expire(&fake, user) - before, chrono::Duration::days(7));
    let session = Session::load(&services, 811).await.unwrap();
    assert_eq!(session.cart.as_ref(), Some(&cart));
    assert_eq!(session.days_code, None);
    assert_eq!(session.promo, None);
    assert_eq!(session.awaiting, None);
    handle_update(&ctx, callback_update(6, 811, "sum")).await;
    let summary = last_text(&server).await;
    assert!(summary.contains("К оплате: <b>$2.99</b>"), "{summary}");
    assert!(last_buttons(&server).await.contains(&"promo".to_string()));
    assert_eq!(
        Session::load(&services, 811).await.unwrap().cart,
        Some(cart)
    );
    assert!(shown(&server).await.iter().all(|t| !t.contains(PROMPT)));
    handle_update(&ctx, callback_update(7, 811, "promo")).await;
    handle_update(&ctx, text_update(8, 811, "WEEK7")).await;
    assert_eq!(
        last_text(&server).await,
        "Вы уже использовали этот промокод"
    );
    assert_eq!(expire(&fake, user) - before, chrono::Duration::days(7));
    db.cleanup().await;
}

#[tokio::test]
async fn код_на_дни_при_оплате_с_несколькими_подписками_спрашивает_куда_добавить() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    let fake = Arc::new(FakeRemnawave::new());
    services.set_remna(Some(fake.clone()));
    let tariff = tariff(&db).await;
    week(&services).await;
    handle_update(&ctx, text_update(1, 812, "/start")).await;
    let client = client_of(&services, 812).await.unwrap();
    let (first, first_user) = subscription(&db, &fake, client.id, tariff.id, 8121).await;
    let (second, second_user) = subscription(&db, &fake, client.id, tariff.id, 8122).await;
    let first_before = expire(&fake, first_user);
    let second_before = expire(&fake, second_user);
    handle_update(&ctx, callback_update(2, 812, "buy")).await;
    assert!(
        last_buttons(&server)
            .await
            .contains(&format!("buy:{first}"))
    );
    handle_update(&ctx, callback_update(3, 812, &format!("buy:{first}"))).await;
    to_promo(&ctx, &server, 812, 4, tariff.id).await;
    let cart = Session::load(&services, 812).await.unwrap().cart.unwrap();
    handle_update(&ctx, text_update(6, 812, "week7")).await;
    assert_eq!(last_text(&server).await, "К какой подписке добавить дни?");
    assert_eq!(
        last_buttons(&server).await,
        vec![
            format!("pcs:{first}"),
            format!("pcs:{second}"),
            "sum".to_string()
        ]
    );
    assert_eq!(
        Session::load(&services, 812)
            .await
            .unwrap()
            .days_code
            .as_deref(),
        Some("WEEK7")
    );
    handle_update(&ctx, callback_update(7, 812, &format!("pcs:{second}"))).await;
    assert_eq!(last_text(&server).await, ADDED);
    assert_eq!(
        last_buttons(&server).await,
        vec!["sum".to_string(), format!("sub:{second}"), "m".to_string()]
    );
    assert_eq!(
        expire(&fake, second_user) - second_before,
        chrono::Duration::days(7)
    );
    assert_eq!(expire(&fake, first_user), first_before);
    handle_update(&ctx, callback_update(8, 812, &format!("pcs:{second}"))).await;
    let summary = last_text(&server).await;
    assert!(summary.contains("К оплате: <b>$2.99</b>"), "{summary}");
    let session = Session::load(&services, 812).await.unwrap();
    assert_eq!(session.cart, Some(cart));
    assert_eq!(session.awaiting, None);
    assert_eq!(
        expire(&fake, second_user) - second_before,
        chrono::Duration::days(7)
    );
    assert!(shown(&server).await.iter().all(|t| !t.contains(PROMPT)));
    db.cleanup().await;
}

#[tokio::test]
async fn номер_подписки_в_списках_бота_считается_по_всем_действующим_подпискам() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    let fake = Arc::new(FakeRemnawave::new());
    services.set_remna(Some(fake.clone()));
    let tariff = tariff(&db).await;
    week(&services).await;
    handle_update(&ctx, text_update(1, 819, "/start")).await;
    let client = client_of(&services, 819).await.unwrap();
    let mut tx = db.store.begin().await.unwrap();
    tx.subscriptions()
        .create(&sn_store::NewSubscription {
            client_id: client.id,
            tariff_id: Some(tariff.id),
            kind: sn_domain::subscription::SubscriptionKind::Paid,
            extra_devices: 0,
            autorenew: sn_domain::subscription::AutoRenewState::default(),
        })
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let (first, _) = subscription(&db, &fake, client.id, tariff.id, 8191).await;
    let (second, _) = subscription(&db, &fake, client.id, tariff.id, 8192).await;
    handle_update(&ctx, callback_update(2, 819, "buy")).await;
    let labels = last_labels(&server).await;
    assert_eq!(labels[0], "Продлить Стандарт · 1", "{labels:?}");
    assert!(
        labels[1].starts_with("Продлить Стандарт · 2 · до "),
        "{labels:?}"
    );
    assert!(
        labels[2].starts_with("Продлить Стандарт · 3 · до "),
        "{labels:?}"
    );
    assert!(
        labels.iter().all(|l| !l.contains("sn_promo_days")),
        "{labels:?}"
    );
    handle_update(&ctx, callback_update(3, 819, &format!("buy:{first}"))).await;
    to_promo(&ctx, &server, 819, 4, tariff.id).await;
    handle_update(&ctx, text_update(6, 819, "week7")).await;
    assert_eq!(last_text(&server).await, "К какой подписке добавить дни?");
    assert_eq!(
        last_buttons(&server).await,
        vec![
            format!("pcs:{first}"),
            format!("pcs:{second}"),
            "sum".to_string()
        ]
    );
    assert_eq!(
        last_labels(&server).await[..2],
        ["Стандарт · 2", "Стандарт · 3"]
    );
    db.cleanup().await;
}

#[tokio::test]
async fn код_на_дни_при_оплате_без_подписки_объясняет_и_возвращает_к_оплате() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    services.set_remna(Some(Arc::new(FakeRemnawave::new())));
    let tariff = tariff(&db).await;
    week(&services).await;
    handle_update(&ctx, text_update(1, 813, "/start")).await;
    handle_update(&ctx, callback_update(2, 813, "buy")).await;
    to_promo(&ctx, &server, 813, 3, tariff.id).await;
    let cart = Session::load(&services, 813).await.unwrap().cart.unwrap();
    assert_eq!(cart.subscription_id, None);
    handle_update(&ctx, text_update(5, 813, "week7")).await;
    assert_eq!(
        last_text(&server).await,
        "Этот промокод добавляет дни к подписке, а подписки пока нет. После оплаты активируйте его в разделе «Промокод»."
    );
    assert_eq!(last_buttons(&server).await, vec!["sum".to_string()]);
    assert_eq!(last_labels(&server).await, vec!["Вернуться к оплате"]);
    let session = Session::load(&services, 813).await.unwrap();
    assert_eq!(session.days_code, None);
    assert_eq!(session.promo, None);
    handle_update(&ctx, callback_update(6, 813, "sum")).await;
    let summary = last_text(&server).await;
    assert!(summary.contains("К оплате: <b>$2.99</b>"), "{summary}");
    assert_eq!(
        Session::load(&services, 813).await.unwrap().cart,
        Some(cart)
    );
    assert!(shown(&server).await.iter().all(|t| !t.contains(PROMPT)));
    db.cleanup().await;
}

#[tokio::test]
async fn код_на_скидку_при_оплате_работает_как_раньше() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    let fake = Arc::new(FakeRemnawave::new());
    services.set_remna(Some(fake.clone()));
    let tariff = tariff(&db).await;
    promo(&services, "ZIMA10", NewPromoValue::Percent { percent: 10 }).await;
    handle_update(&ctx, text_update(1, 814, "/start")).await;
    let client = client_of(&services, 814).await.unwrap();
    let (_, user) = subscription(&db, &fake, client.id, tariff.id, 814).await;
    let before = expire(&fake, user);
    handle_update(&ctx, callback_update(2, 814, "buy")).await;
    to_promo(&ctx, &server, 814, 3, tariff.id).await;
    handle_update(&ctx, text_update(5, 814, "zima10")).await;
    let summary = last_text(&server).await;
    assert!(summary.contains("Промокод ZIMA10, −10%"), "{summary}");
    assert!(!summary.contains("К оплате: <b>$2.99</b>"), "{summary}");
    let buttons = last_buttons(&server).await;
    assert!(buttons.contains(&"nopromo".to_string()), "{buttons:?}");
    assert!(!buttons.contains(&"promo".to_string()), "{buttons:?}");
    let session = Session::load(&services, 814).await.unwrap();
    assert_eq!(session.promo.as_deref(), Some("ZIMA10"));
    assert_eq!(session.days_code, None);
    assert_eq!(expire(&fake, user), before);
    handle_update(&ctx, callback_update(6, 814, "nopromo")).await;
    let plain = last_text(&server).await;
    assert!(plain.contains("К оплате: <b>$2.99</b>"), "{plain}");
    assert_eq!(Session::load(&services, 814).await.unwrap().promo, None);
    handle_update(&ctx, callback_update(7, 814, "promo")).await;
    handle_update(&ctx, text_update(8, 814, "nope")).await;
    assert!(last_text(&server).await.contains("Такого промокода нет"));
    assert_eq!(
        last_buttons(&server).await,
        vec!["promo".to_string(), "sum".to_string()]
    );
    db.cleanup().await;
}

async fn mailed(db: &TestDb, client: ClientId, code: &str) {
    let mut conn = db.store.conn().await.unwrap();
    sqlx::query(
        "WITH r AS (INSERT INTO auto_broadcasts (trigger, amount, text) VALUES ('lapsed', 30, 'Текст') RETURNING id), \
         b AS (INSERT INTO broadcasts (text, audience, status, rule_id, rule_day, rule_version, rule_locale) \
             SELECT 'Текст', '{}', 'done', id, current_date, 1, 'ru' FROM r RETURNING id, rule_id), \
         p AS (INSERT INTO promo_codes (code, kind, percent, max_uses, owner_client_id) \
             VALUES ($2, 'percent', 20, 1, $1) RETURNING id) \
         INSERT INTO auto_broadcast_codes (broadcast_id, client_id, rule_id, percent, days, state, promo_id, issued_at) \
         SELECT b.id, $1, b.rule_id, 20, 7, 'sent', p.id, now() FROM b, p",
    )
    .bind(client.0)
    .bind(code)
    .execute(conn.conn())
    .await
    .unwrap();
}

#[tokio::test]
async fn личный_код_из_рассылки_применяется_кнопкой() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    services.set_remna(Some(Arc::new(FakeRemnawave::new())));
    let tariff = tariff(&db).await;
    handle_update(&ctx, text_update(1, 815, "/start")).await;
    let client = client_of(&services, 815).await.unwrap();
    handle_update(&ctx, callback_update(2, 815, "buy")).await;
    handle_update(&ctx, callback_update(3, 815, &format!("t:{}", tariff.id))).await;
    assert!(last_text(&server).await.contains("К оплате: <b>$2.99</b>"));
    assert!(!last_buttons(&server).await.contains(&"mypromo".to_string()));
    handle_update(&ctx, callback_update(4, 815, "mypromo")).await;
    assert!(last_text(&server).await.contains("К оплате: <b>$2.99</b>"));
    assert_eq!(Session::load(&services, 815).await.unwrap().promo, None);

    mailed(&db, client.id, "SALE-AB23CD").await;
    handle_update(&ctx, callback_update(5, 815, "sum")).await;
    let buttons = last_buttons(&server).await;
    let at = |name: &str| buttons.iter().position(|b| b == name);
    assert_eq!(at("promo"), at("mypromo").map(|at| at + 1), "{buttons:?}");
    assert!(
        last_labels(&server)
            .await
            .contains(&"Применить ваш промокод −20%".to_string())
    );
    handle_update(&ctx, callback_update(6, 815, "mypromo")).await;
    let summary = last_text(&server).await;
    assert!(summary.contains("Промокод SALE-AB23CD, −20%"), "{summary}");
    let buttons = last_buttons(&server).await;
    assert!(buttons.contains(&"nopromo".to_string()), "{buttons:?}");
    assert!(!buttons.contains(&"mypromo".to_string()), "{buttons:?}");
    assert_eq!(
        Session::load(&services, 815)
            .await
            .unwrap()
            .promo
            .as_deref(),
        Some("SALE-AB23CD")
    );
    handle_update(&ctx, callback_update(7, 815, "nopromo")).await;
    assert!(last_buttons(&server).await.contains(&"mypromo".to_string()));
    db.cleanup().await;
}

#[tokio::test]
async fn личный_код_на_сумму_применяется_кнопкой() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    services.set_remna(Some(Arc::new(FakeRemnawave::new())));
    let tariff = tariff(&db).await;
    for (chat, code, cents, label, left) in [
        (
            818,
            "SALE-AB23CE",
            100,
            "Применить ваш промокод −$1",
            "$1.99",
        ),
        (
            819,
            "SALE-AB23CF",
            150_050,
            "Применить ваш промокод −$1\u{a0}500.50",
            "$0.30",
        ),
    ] {
        handle_update(&ctx, text_update(chat, chat, "/start")).await;
        let client = client_of(&services, chat).await.unwrap();
        mailed(&db, client.id, code).await;
        let mut conn = db.store.conn().await.unwrap();
        sqlx::query(
            "UPDATE promo_codes SET kind = 'fixed', percent = NULL, amount_minor = $2, currency = 'USD' \
             WHERE code = $1",
        )
        .bind(code)
        .bind(i64::from(cents))
        .execute(conn.conn())
        .await
        .unwrap();
        drop(conn);
        let update = chat * 10;
        handle_update(&ctx, callback_update(update, chat, "buy")).await;
        handle_update(
            &ctx,
            callback_update(update + 1, chat, &format!("t:{}", tariff.id)),
        )
        .await;
        let labels = last_labels(&server).await;
        assert!(labels.contains(&label.to_string()), "{labels:?}");
        handle_update(&ctx, callback_update(update + 2, chat, "mypromo")).await;
        let summary = last_text(&server).await;
        assert!(summary.contains(&format!("Промокод {code}")), "{summary}");
        assert!(
            summary.contains(&format!("К оплате: <b>{left}</b>")),
            "{summary}"
        );
        assert_eq!(
            Session::load(&services, chat)
                .await
                .unwrap()
                .promo
                .as_deref(),
            Some(code)
        );
    }
    db.cleanup().await;
}

#[tokio::test]
async fn в_разделе_промокод_код_на_дни_работает_как_раньше() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    let fake = Arc::new(FakeRemnawave::new());
    services.set_remna(Some(fake.clone()));
    let tariff = tariff(&db).await;
    week(&services).await;

    handle_update(&ctx, text_update(1, 815, "/start")).await;
    let client = client_of(&services, 815).await.unwrap();
    let (sub, user) = subscription(&db, &fake, client.id, tariff.id, 815).await;
    let before = expire(&fake, user);
    handle_update(&ctx, callback_update(2, 815, "x:promo")).await;
    assert_eq!(
        last_text(&server).await,
        "Введите промокод. Скидку применим при оплате, а бесплатные дни сразу добавим к подписке."
    );
    assert_eq!(last_buttons(&server).await, vec!["m".to_string()]);
    handle_update(&ctx, text_update(3, 815, "week7")).await;
    assert_eq!(last_text(&server).await, ADDED);
    assert_eq!(
        last_buttons(&server).await,
        vec![format!("sub:{sub}"), "m".to_string()]
    );
    assert_eq!(expire(&fake, user) - before, chrono::Duration::days(7));

    handle_update(&ctx, text_update(4, 816, "/start")).await;
    let client = client_of(&services, 816).await.unwrap();
    let (first, first_user) = subscription(&db, &fake, client.id, tariff.id, 8161).await;
    let (second, second_user) = subscription(&db, &fake, client.id, tariff.id, 8162).await;
    let first_before = expire(&fake, first_user);
    let second_before = expire(&fake, second_user);
    handle_update(&ctx, callback_update(5, 816, "x:promo")).await;
    handle_update(&ctx, text_update(6, 816, "week7")).await;
    assert_eq!(last_text(&server).await, "К какой подписке добавить дни?");
    assert_eq!(
        last_buttons(&server).await,
        vec![
            format!("pc:{first}"),
            format!("pc:{second}"),
            "m".to_string()
        ]
    );
    handle_update(&ctx, callback_update(7, 816, &format!("pc:{first}"))).await;
    assert_eq!(last_text(&server).await, ADDED);
    assert_eq!(
        last_buttons(&server).await,
        vec![format!("sub:{first}"), "m".to_string()]
    );
    assert_eq!(
        expire(&fake, first_user) - first_before,
        chrono::Duration::days(7)
    );
    assert_eq!(expire(&fake, second_user), second_before);
    handle_update(&ctx, callback_update(8, 816, &format!("pc:{first}"))).await;
    assert!(last_text(&server).await.contains(PROMPT));
    assert_eq!(
        Session::load(&services, 816).await.unwrap().awaiting,
        Some(Awaiting::PromoCode)
    );

    handle_update(&ctx, text_update(9, 817, "/start")).await;
    handle_update(&ctx, callback_update(10, 817, "x:promo")).await;
    handle_update(&ctx, text_update(11, 817, "week7")).await;
    assert_eq!(
        last_text(&server).await,
        "Промокод добавляет дни к подписке, а подходящей подписки нет"
    );
    assert_eq!(last_buttons(&server).await, vec!["m".to_string()]);
    db.cleanup().await;
}

#[tokio::test]
async fn сохранённые_правки_убранной_кнопки_не_мешают_текстам_бота() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    services.set_remna(Some(Arc::new(FakeRemnawave::new())));
    {
        let mut conn = services.store().conn().await.unwrap();
        conn.settings()
            .set(
                CONTENT_KEY,
                &serde_json::json!({
                    "texts": { "buy.ask_promo": "Ваш промокод:" },
                    "buttons": {
                        "buy.btn.promo_activate": { "text": "🎁 Активировать" },
                        "buy.btn.back_to_payment": { "text": "↩️ К оплате" }
                    },
                    "en": { "buttons": { "buy.btn.promo_activate": "Activate it" } }
                }),
                None,
            )
            .await
            .unwrap();
    }
    services.reload().await.unwrap();
    let view = services.bot_content_ops().content().await.unwrap();
    assert!(
        view.entries
            .iter()
            .all(|e| e.key != "buy.btn.promo_activate")
    );
    let back = view
        .entries
        .iter()
        .find(|e| e.key == "buy.btn.back_to_payment")
        .unwrap();
    assert_eq!(
        back.button.as_ref().and_then(|b| b.text.as_deref()),
        Some("↩️ К оплате")
    );
    let admin = services
        .auth()
        .upsert_owner("owner@example.com", "пароль-владельца-промокодов")
        .await
        .unwrap()
        .0;
    let mut update = ContentUpdate::default();
    update.texts.insert(
        "buy.promo_days_later".into(),
        Some("Сначала оплата, потом промокод на дни.".into()),
    );
    services
        .bot_content_ops()
        .update_content(&update, admin)
        .await
        .unwrap();
    let tariff = tariff(&db).await;
    week(&services).await;
    handle_update(&ctx, text_update(1, 818, "/start")).await;
    handle_update(&ctx, callback_update(2, 818, "buy")).await;
    handle_update(&ctx, callback_update(3, 818, &format!("t:{}", tariff.id))).await;
    handle_update(&ctx, callback_update(4, 818, "promo")).await;
    assert_eq!(last_text(&server).await, "Ваш промокод:");
    handle_update(&ctx, text_update(5, 818, "week7")).await;
    assert_eq!(
        last_text(&server).await,
        "Сначала оплата, потом промокод на дни."
    );
    assert_eq!(last_labels(&server).await, vec!["↩️ К оплате"]);
    db.cleanup().await;
}

#[tokio::test]
async fn код_с_тарифом_сразу_оформляет_первую_подписку() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    let fake = Arc::new(FakeRemnawave::new());
    fake.set_squads(vec![sn_remnawave::InternalSquad {
        uuid: uuid::Uuid::from_u128(1),
        name: "Германия".into(),
        view_position: 0,
        info: sn_remnawave::SquadInfo::default(),
        inbounds: Vec::new(),
    }]);
    services.set_remna(Some(fake));
    let tariff = tariff(&db).await;
    sn_modules::catalog::promo::create(
        &services.module_context(),
        &serde_json::from_value(serde_json::json!({
            "code": "START7", "kind": "days", "days": 7, "first_tariff_id": tariff.id,
        }))
        .unwrap(),
        None,
    )
    .await
    .unwrap();
    week(&services).await;
    handle_update(&ctx, text_update(1, 831, "/start")).await;
    handle_update(&ctx, callback_update(2, 831, "x:promo")).await;
    handle_update(&ctx, text_update(3, 831, "week7")).await;
    assert_eq!(
        last_text(&server).await,
        "Промокод добавляет дни к подписке, а подходящей подписки нет"
    );
    handle_update(&ctx, callback_update(4, 831, "x:promo")).await;
    handle_update(&ctx, text_update(5, 831, "start7")).await;
    assert_eq!(
        last_text(&server).await,
        "Подписка на 7\u{a0}дней оформлена. Пришлём сообщение, как только она заработает."
    );
    assert_eq!(
        last_buttons(&server).await,
        vec!["subs".to_string(), "m".to_string()]
    );
    let client = client_of(&services, 831).await.unwrap();
    let order: sn_domain::ids::OrderId = {
        let mut conn = services.store().conn().await.unwrap();
        sn_domain::ids::OrderId(
            sqlx::query_scalar("SELECT id FROM orders WHERE client_id = $1")
                .bind(client.id.0)
                .fetch_one(conn.conn())
                .await
                .unwrap(),
        )
    };
    let done = services.fulfillment().run(order).await.unwrap();
    assert!(
        matches!(
            done,
            sn_services::fulfillment::FulfillmentOutcome::Done { .. }
        ),
        "{done:?}"
    );
    let list = services
        .subscriptions()
        .list_for_client(client.id)
        .await
        .unwrap();
    assert_eq!(list.len(), 1);
    assert!(list[0].subscription.remna.is_some());
    handle_update(&ctx, callback_update(6, 831, "x:promo")).await;
    handle_update(&ctx, text_update(7, 831, "week7")).await;
    assert_eq!(last_text(&server).await, ADDED);
    db.cleanup().await;
}
