use super::*;
use sn_domain::bot_layout::{LinkButton, Screen as LayoutScreen};
use sn_domain::client::{Client, Languages, Locale};
use sn_domain::ids::{AdminId, ClientId};
use sn_domain::ledger::{LedgerKind, NewLedgerEntry, Wallet};
use sn_domain::module::ModuleId;
use sn_domain::money::{Currency, Money};
use sn_domain::order::{NewOrder, OrderKind, PurchaseIntent};
use sn_domain::payment::{NewPayment, ProviderId, providers};
use sn_modules::catalog::referral::terms::{self, TermsDraft};
use sn_services::bot_content::{ContentUpdate, TranslationUpdate};
use sn_services::bot_layout::LayoutUpdate;
use sn_services::settings::ModuleConfigUpdate;
use std::collections::BTreeMap;

const OWN: &str = "<b>Рефералы 1 уровня: {percent1}%</b>\n\
    Переходов по вашей ссылке: {invited1}\n\
    Купили подписку: {buyers}\n\
    Доход с 1 уровня: {income1}\n\
    \n\
    <b>Рефералы 2 уровня: {percent2}%</b>\n\
    Приглашено вашими рефералами: {invited2}\n\
    Доход со 2 уровня: {income2}\n\
    \n\
    <b>Рефералы 3 уровня: {percent3}%</b>\n\
    Доход с 3 уровня: {income3}\n\
    \n\
    Всего: {earned}\n\
    Выведено: {withdrawn}\n\
    Потрачено: {transferred}\n\
    Доступно: {balance}\n\
    \n\
    Бот: <code>{bot_link}</code>\n\
    Сайт: <code>{site_link}</code>\n\
    \n\
    Вывести можно от {min_withdrawal}.";

async fn owner(services: &Services) -> AdminId {
    services
        .auth()
        .upsert_owner("owner@example.com", "пароль-владельца-рефералки")
        .await
        .unwrap()
        .0
}

async fn texts(services: &Services, admin: AdminId, values: &[(&str, &str)]) {
    let update = ContentUpdate {
        texts: values
            .iter()
            .map(|(key, value)| (key.to_string(), Some(value.to_string())))
            .collect(),
        ..ContentUpdate::default()
    };
    services
        .bot_content_ops()
        .update_content(&update, admin)
        .await
        .unwrap();
}

async fn config(services: &Services, admin: AdminId, config: serde_json::Value) {
    let serde_json::Value::Object(config) = config else {
        panic!("настройки — объект");
    };
    services
        .settings_ops()
        .update_module_config(
            ModuleId::Referral,
            &ModuleConfigUpdate {
                config,
                clear: Vec::new(),
            },
            admin,
        )
        .await
        .unwrap();
}

async fn public_url(services: &Services, url: &str) {
    let mut conn = services.store().conn().await.unwrap();
    conn.settings()
        .set(
            sn_domain::settings::keys::PUBLIC_URL,
            &serde_json::json!(url),
            None,
        )
        .await
        .unwrap();
    drop(conn);
    services.reload().await.unwrap();
}

async fn gifts(services: &Services) {
    let draft: TermsDraft = serde_json::from_value(serde_json::json!({ "model": "gift" })).unwrap();
    let mut tx = services.store().begin().await.unwrap();
    terms::save(&mut tx, &draft, None).await.unwrap();
    tx.commit().await.unwrap();
}

fn english(id: i64, data: Option<&str>) -> Update {
    let from = serde_json::json!({
        "id": 912, "is_bot": false, "first_name": "Ann", "language_code": "en"
    });
    let message = serde_json::json!({
        "message_id": id, "from": from, "chat": { "id": 912, "type": "private" },
        "date": 1, "text": "/start"
    });
    serde_json::from_value(match data {
        None => serde_json::json!({ "update_id": id, "message": message }),
        Some(data) => serde_json::json!({
            "update_id": id,
            "callback_query": {
                "id": format!("cb{id}"), "from": from, "data": data, "message": message
            }
        }),
    })
    .unwrap()
}

async fn layout(services: &Services, admin: AdminId, update: LayoutUpdate) {
    services.bot_layout().update(&update, admin).await.unwrap();
}

async fn join(ctx: &BotCtx, services: &Services, update: i64, chat: i64, from: &Client) -> Client {
    let code = {
        let mut conn = services.store().conn().await.unwrap();
        referral::ensure_code(&mut conn, from.id).await.unwrap()
    };
    handle_update(
        ctx,
        text_update(update, chat, &format!("/start ref_{code}")),
    )
    .await;
    services.events().dispatch_pending(50).await.unwrap();
    client_of(services, chat).await.unwrap()
}

async fn pays(services: &Services, client: ClientId, minor: i64) {
    let amount = Money::new(minor, Currency::Usd);
    let payment = {
        let mut tx = services.store().begin().await.unwrap();
        let order = tx
            .orders()
            .create(&NewOrder {
                client_id: client,
                subscription_id: None,
                kind: OrderKind::TopUp,
                intent: PurchaseIntent::TopUp { amount },
                quote: sn_domain::pricing::topup_quote(amount, services.settings().topup_limits())
                    .unwrap(),
                snapshot: None,
            })
            .await
            .unwrap();
        let payment = tx
            .payments()
            .create(&NewPayment {
                order_id: order.id,
                client_id: client,
                provider: ProviderId::from(providers::CRYPTOPAY),
                method: None,
                amount: amount.into(),
                expires_at: None,
            })
            .await
            .unwrap();
        tx.commit().await.unwrap();
        payment
    };
    let paid = sn_payments::WebhookOutcome {
        event_key: format!("ref-screen-{}", payment.id.0),
        payment: Some(sn_payments::PaymentRef::Payment(payment.id)),
        provider_txid: Some(format!("ref-screen-{}", payment.id.0)),
        status: sn_payments::ProviderStatus::Paid,
        amount: Some(payment.amount),
        saved_method: None,
        reply: sn_payments::WebhookReply::ok(),
        signal: None,
    };
    services
        .inbox()
        .apply_outcome(providers::CRYPTOPAY, &paid)
        .await
        .unwrap();
    for _ in 0..2 {
        services.events().dispatch_pending(50).await.unwrap();
    }
}

async fn money(services: &Services, client: ClientId, minor: i64) {
    let mut tx = services.store().begin().await.unwrap();
    tx.ledger()
        .append(&NewLedgerEntry {
            client_id: client,
            wallet: Wallet::Referral,
            amount: Money::new(minor, Currency::Usd),
            kind: LedgerKind::Contest,
            order_id: None,
            payment_id: None,
            admin_id: None,
            comment: None,
            idempotency_key: Some(format!("test:screen:{}:{minor}", client.0)),
        })
        .await
        .unwrap();
    tx.commit().await.unwrap();
}

async fn open(ctx: &BotCtx, server: &MockServer, update: i64, chat: i64) -> String {
    handle_update(ctx, callback_update(update, chat, "x:referral")).await;
    last_text(server).await
}

async fn rows(server: &MockServer) -> Vec<Vec<String>> {
    sent(server)
        .await
        .last()
        .and_then(|b| b["reply_markup"]["inline_keyboard"].as_array().cloned())
        .unwrap_or_default()
        .iter()
        .map(|row| {
            row.as_array()
                .unwrap()
                .iter()
                .map(|b| b["text"].as_str().unwrap().to_string())
                .collect()
        })
        .collect()
}

async fn button(server: &MockServer, label: &str) -> serde_json::Value {
    sent(server)
        .await
        .last()
        .and_then(|b| b["reply_markup"]["inline_keyboard"].as_array().cloned())
        .unwrap_or_default()
        .iter()
        .flat_map(|row| row.as_array().unwrap().clone())
        .find(|b| b["text"] == label)
        .unwrap_or_else(|| panic!("нет кнопки {label}"))
}

#[tokio::test]
async fn баланс_отличает_остатки_от_расходов_и_начислений_с_учётом_переноса() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    let admin = owner(&services).await;
    let update = serde_json::from_value(serde_json::json!({
        "texts": {"bal.screen": "{balance} / {referral_balance}\nРасходы {spent}\nДоход {earned}"},
        "buttons": {"bal.btn.topup": {}, "bal.btn.referral": {}}
    }))
    .unwrap();
    services
        .bot_content_ops()
        .update_content(&update, admin)
        .await
        .unwrap();
    handle_update(&ctx, text_update(1, 916, "/start")).await;
    let client = client_of(&services, 916).await.unwrap();
    handle_update(&ctx, callback_update(2, 916, "bal")).await;
    assert_eq!(
        last_text(&server).await,
        "$0.00 / $0.00\nРасходы $0.00\nДоход $0.00"
    );
    assert_eq!(last_buttons(&server).await, ["amounts", "x:referral", "m"]);

    let friend = join(&ctx, &services, 3, 917, &client).await;
    pays(&services, friend.id, 1_000).await;
    pays(&services, client.id, 700).await;
    sqlx::query(
        "INSERT INTO legacy_referral_credits (source, old_id, referrer_id, amount_minor, currency, earned_at) \
         VALUES ('test', '1', $1, 150, 'USD', now()), ('test', '2', $1, 999, 'RUB', now())"
    ).bind(client.id.0).execute(db.store.pool()).await.unwrap();
    // Перенесённые платежи не меняют остаток. Считаются только 5 + (4 - 1,25).
    sqlx::query(
        "WITH old AS (INSERT INTO orders (client_id, kind, intent, quote, currency, total_minor) \
         VALUES ($1, 'renewal', '{}', '{}', 'USD', 500) RETURNING id) \
         INSERT INTO payments (order_id, client_id, provider, amount_minor, currency, status, refunded_minor) \
         SELECT old.id, client, 'balance', amount, currency, status, refunded FROM old CROSS JOIN (VALUES \
         ($1::bigint, 500, 'USD', 'paid', 0), ($1, 400, 'USD', 'partially_refunded', 125), \
         ($1, 200, 'USD', 'refunded', 200), ($1, 999, 'USD', 'pending', 0), \
         ($1, 999, 'RUB', 'paid', 0), ($2, 999, 'USD', 'paid', 0) \
         ) p(client, amount, currency, status, refunded)"
    ).bind(client.id.0).bind(friend.id.0).execute(db.store.pool()).await.unwrap();
    handle_update(&ctx, callback_update(4, 916, "bal")).await;
    assert_eq!(
        last_text(&server).await,
        "$7.00 / $3.00\nРасходы $7.75\nДоход $4.50"
    );
    assert_eq!(
        last_buttons(&server).await,
        ["amounts", "ref:t", "x:referral", "m"]
    );
    handle_update(&ctx, callback_update(5, 916, "x:referral")).await;
    assert!(last_text(&server).await.contains("$4.50"));
    services
        .modules()
        .set_enabled(services.store(), ModuleId::Referral, false, None)
        .await
        .unwrap();
    handle_update(&ctx, callback_update(6, 916, "bal")).await;
    assert_eq!(last_buttons(&server).await, ["amounts", "m"]);
    assert!(!last_text(&server).await.contains("Доход"));
    db.cleanup().await;
}

#[tokio::test]
async fn свой_текст_реферального_экрана_с_уровнями_доходом_и_ссылками() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    let admin = owner(&services).await;
    handle_update(&ctx, text_update(1, 901, "/start")).await;
    let top = client_of(&services, 901).await.unwrap();
    let standard = open(&ctx, &server, 2, 901).await;
    assert!(
        standard.starts_with("<b>Пригласить друга</b>"),
        "{standard}"
    );

    texts(&services, admin, &[("ref.screen", OWN)]).await;
    let friend = join(&ctx, &services, 3, 902, &top).await;
    join(&ctx, &services, 4, 903, &top).await;
    let second = join(&ctx, &services, 5, 904, &friend).await;
    pays(&services, friend.id, 1_000).await;
    pays(&services, second.id, 2_000).await;

    let code = {
        let mut conn = services.store().conn().await.unwrap();
        referral::ensure_code(&mut conn, top.id).await.unwrap()
    };
    let bot = format!("https://t.me/stealth_test_bot?start=ref_{code}");
    let expected = format!(
        "<b>Рефералы 1 уровня: 30%</b>\n\
         Переходов по вашей ссылке: 2\n\
         Купили подписку: 1\n\
         Доход с 1 уровня: $3.00\n\
         \n\
         <b>Рефералы 2 уровня: 10%</b>\n\
         Приглашено вашими рефералами: 1\n\
         Доход со 2 уровня: $2.00\n\
         \n\
         <b>Рефералы 3 уровня: 10%</b>\n\
         Доход с 3 уровня: $0.00\n\
         \n\
         Всего: $5.00\n\
         Выведено: $0.00\n\
         Потрачено: $0.00\n\
         Доступно: $5.00\n\
         \n\
         Бот: <code>{bot}</code>"
    );
    assert_eq!(open(&ctx, &server, 6, 901).await, expected);
    public_url(&services, "https://vpn.example.com/").await;
    assert_eq!(
        open(&ctx, &server, 13, 901).await,
        format!("{expected}\nСайт: <code>https://vpn.example.com/?ref={code}</code>")
    );

    config(
        &services,
        admin,
        serde_json::json!({
            "withdraw_min": "5", "level2_percent": "0", "level3_percent": "0"
        }),
    )
    .await;
    let shown = open(&ctx, &server, 7, 901).await;
    assert!(shown.contains("<b>Рефералы 2 уровня: 0%</b>"), "{shown}");
    assert!(!shown.contains("3 уровня"), "{shown}");
    assert!(shown.contains("$2.00\n\nВсего: $5.00\n"), "{shown}");
    assert!(shown.ends_with("\n\nВывести можно от $5.00."), "{shown}");

    handle_update(&ctx, callback_update(8, 901, "ref:m:card")).await;
    handle_update(&ctx, text_update(9, 901, "5")).await;
    handle_update(&ctx, text_update(10, 901, "4111 1111 1111 1111")).await;
    let request = last_text(&server).await;
    assert!(request.contains("принята"), "{request}");
    let shown = open(&ctx, &server, 11, 901).await;
    assert!(
        shown.contains("Вывести можно от $5.00.\n\nЗаявка №")
            && shown.contains(" на $5.00: на рассмотрении"),
        "{shown}"
    );
    assert!(shown.contains("Доступно: $0.00"), "{shown}");
    assert!(
        rows(&server).await[0][0].starts_with("Отменить заявку №"),
        "{:?}",
        rows(&server).await
    );

    config(
        &services,
        admin,
        serde_json::json!({ "withdrawals": "false" }),
    )
    .await;
    let shown = open(&ctx, &server, 12, 901).await;
    assert!(!shown.contains("Вывести можно"), "{shown}");
    assert!(!shown.contains("Выведено"), "{shown}");
    db.cleanup().await;
}

#[tokio::test]
async fn свой_текст_не_трогает_подарок_за_друга_и_английский_экран() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    let admin = owner(&services).await;
    handle_update(&ctx, text_update(1, 911, "/start")).await;
    texts(
        &services,
        admin,
        &[("ref.screen", "Ваши {percent1}% и {balance}")],
    )
    .await;
    assert_eq!(open(&ctx, &server, 2, 911).await, "Ваши 30% и $0.00");

    services
        .settings_ops()
        .update_languages(
            &Languages {
                english: true,
                default: Locale::Ru,
            },
            admin,
        )
        .await
        .unwrap();
    handle_update(&ctx, english(20, None)).await;
    handle_update(&ctx, english(21, Some("x:referral"))).await;
    let shown = last_text(&server).await;
    assert!(shown.starts_with("<b>Invite a friend</b>"), "{shown}");
    let update = ContentUpdate {
        en: Some(TranslationUpdate {
            texts: BTreeMap::from([(
                "ref.screen".to_string(),
                Some("Your {percent1}%, {balance}".to_string()),
            )]),
            buttons: BTreeMap::new(),
        }),
        ..ContentUpdate::default()
    };
    services
        .bot_content_ops()
        .update_content(&update, admin)
        .await
        .unwrap();
    handle_update(&ctx, english(22, Some("x:referral"))).await;
    assert_eq!(last_text(&server).await, "Your 30%, $0.00");
    assert_eq!(open(&ctx, &server, 4, 911).await, "Ваши 30% и $0.00");

    gifts(&services).await;
    let shown = open(&ctx, &server, 3, 911).await;
    assert!(
        shown.starts_with("<b>Пригласить друга</b>\nЗа первую оплату"),
        "{shown}"
    );
    db.cleanup().await;
}

#[tokio::test]
async fn кнопки_реферального_экрана_переставляются_и_дополняются() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    let admin = owner(&services).await;
    handle_update(&ctx, text_update(1, 921, "/start")).await;
    let client = client_of(&services, 921).await.unwrap();
    open(&ctx, &server, 2, 921).await;
    assert_eq!(rows(&server).await, [["Поделиться ссылкой"], ["В меню"]]);
    let plain = button(&server, "Поделиться ссылкой").await;
    assert!(
        !plain["url"].as_str().unwrap().contains("&text="),
        "{plain}"
    );

    layout(
        &services,
        admin,
        LayoutUpdate {
            layouts: BTreeMap::from([(
                "referral".to_string(),
                Some(
                    [
                        vec!["ref.btn.share", "link.help"],
                        vec!["ref.btn.buy"],
                        vec!["ref.btn.transfer", "ref.btn.withdraw"],
                        vec!["common.btn.menu"],
                    ]
                    .into_iter()
                    .map(|row| row.into_iter().map(str::to_string).collect())
                    .collect(),
                ),
            )]),
            hidden: BTreeMap::from([("ref.btn.buy".to_string(), false)]),
            links: Some(vec![LinkButton {
                key: "link.help".into(),
                screen: LayoutScreen::Referral,
                text: "Инструкции".into(),
                text_en: String::new(),
                url: "https://example.com/help".into(),
                style: None,
                hidden: false,
                show: sn_domain::bot_layout::Audience::All,
            }]),
            ..LayoutUpdate::default()
        },
    )
    .await;
    texts(
        &services,
        admin,
        &[("ref.share_text", "<b>Мой</b> VPN & {brand}")],
    )
    .await;
    open(&ctx, &server, 3, 921).await;
    assert_eq!(
        rows(&server).await,
        vec![
            vec!["Поделиться ссылкой", "Инструкции"],
            vec!["Купить или продлить"],
            vec!["В меню"]
        ]
    );
    let help = button(&server, "Инструкции").await;
    assert_eq!(help["url"], "https://example.com/help");
    let buy = button(&server, "Купить или продлить").await;
    assert_eq!(buy["callback_data"], "buy");
    let share = button(&server, "Поделиться ссылкой").await;
    let brand = crate::text::url_encode(&services.settings().brand_name);
    assert!(
        share["url"]
            .as_str()
            .unwrap()
            .ends_with(&format!("&text=%D0%9C%D0%BE%D0%B9%20VPN%20%26%20{brand}")),
        "{share}"
    );

    money(&services, client.id, 700).await;
    open(&ctx, &server, 4, 921).await;
    assert_eq!(
        rows(&server).await[2],
        ["Перевести на баланс", "Вывести деньги"]
    );
    db.cleanup().await;
}

#[tokio::test]
async fn вывод_виден_и_при_пустом_балансе_только_когда_это_включили() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    let admin = owner(&services).await;
    handle_update(&ctx, text_update(1, 931, "/start")).await;
    let client = client_of(&services, 931).await.unwrap();
    config(
        &services,
        admin,
        serde_json::json!({ "withdraw_min": "30" }),
    )
    .await;
    open(&ctx, &server, 2, 931).await;
    assert!(!last_buttons(&server).await.contains(&"ref:w".to_string()));
    handle_update(&ctx, callback_update(3, 931, "ref:w")).await;
    assert_eq!(last_text(&server).await, "Как получить деньги?");

    layout(
        &services,
        admin,
        LayoutUpdate {
            withdraw_always: Some(true),
            ..LayoutUpdate::default()
        },
    )
    .await;
    let label = ContentUpdate {
        buttons: BTreeMap::from([(
            "ref.btn.withdraw".to_string(),
            Some(sn_domain::bot_content::ButtonOverride {
                text: Some("Заявка на вывод (от {min_withdrawal})".into()),
                ..Default::default()
            }),
        )]),
        ..ContentUpdate::default()
    };
    services
        .bot_content_ops()
        .update_content(&label, admin)
        .await
        .unwrap();
    open(&ctx, &server, 4, 931).await;
    assert_eq!(
        rows(&server).await,
        [
            ["Заявка на вывод (от $30.00)"],
            ["Поделиться ссылкой"],
            ["В меню"]
        ]
    );
    handle_update(&ctx, callback_update(5, 931, "ref:w")).await;
    assert_eq!(
        last_text(&server).await,
        "На вывод пока не хватает: на реферальном балансе $0.00.\nЗаявку можно оставить от $30.00."
    );
    assert_eq!(last_buttons(&server).await, ["x:referral"]);

    money(&services, client.id, 2_999).await;
    handle_update(&ctx, callback_update(6, 931, "ref:w")).await;
    assert!(last_text(&server).await.contains("балансе $29.99."));
    money(&services, client.id, 1).await;
    handle_update(&ctx, callback_update(7, 931, "ref:w")).await;
    assert_eq!(last_text(&server).await, "Как получить деньги?");

    config(&services, admin, serde_json::json!({ "withdraw_min": "0" })).await;
    let other = {
        handle_update(&ctx, text_update(8, 932, "/start")).await;
        client_of(&services, 932).await.unwrap()
    };
    assert_ne!(other.id, client.id);
    open(&ctx, &server, 9, 932).await;
    assert_eq!(rows(&server).await[0], ["Заявка на вывод (от $0.00)"]);
    handle_update(&ctx, callback_update(10, 932, "ref:w")).await;
    assert_eq!(
        last_text(&server).await,
        "На вывод пока не хватает: на реферальном балансе $0.00."
    );

    gifts(&services).await;
    open(&ctx, &server, 11, 932).await;
    assert!(!last_buttons(&server).await.contains(&"ref:w".to_string()));
    db.cleanup().await;
}
