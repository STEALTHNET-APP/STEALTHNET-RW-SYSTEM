use super::*;
use sn_domain::ledger::{LedgerKind, NewLedgerEntry, Wallet};
use sn_domain::module::ModuleId;
use sn_domain::money::{Currency, Money};
use sn_services::ServiceError;
use sn_services::settings::ModuleConfigUpdate;

async fn referral_config(
    services: &Services,
    config: serde_json::Value,
) -> Result<(), ServiceError> {
    let (owner, _) = services
        .auth()
        .upsert_owner("owner@example.com", "очень-надёжный-пароль")
        .await
        .unwrap();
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
            owner,
        )
        .await
        .map(|_| ())
}

async fn referral_money(services: &Services, client: ClientId, minor: i64) {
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
            idempotency_key: Some(format!("test:referral:{}", client.0)),
        })
        .await
        .unwrap();
    tx.commit().await.unwrap();
}

#[tokio::test]
async fn кнопки_вывода_в_боте_берутся_из_настроек() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    handle_update(&ctx, text_update(1, 731, "/start")).await;
    let client = client_of(&services, 731).await.unwrap();
    referral_money(&services, client.id, 2000).await;

    handle_update(&ctx, callback_update(2, 731, "ref:w")).await;
    assert_eq!(
        last_buttons(&server).await,
        ["ref:m:sbp", "ref:m:card", "ref:m:usdt_trc20", "x:referral"]
    );
    assert_eq!(
        &last_labels(&server).await[..3],
        ["СБП", "Банковская карта", "USDT (TRC20)"]
    );

    let refused = referral_config(
        &services,
        serde_json::json!({ "payout_methods": [
            { "id": "sbp", "title": "СБП", "hint": "", "check": "phone", "enabled": false }
        ] }),
    )
    .await
    .unwrap_err();
    assert!(
        refused.to_string().contains("включите хотя бы один способ"),
        "{refused}"
    );

    referral_config(
        &services,
        serde_json::json!({
            "withdraw_min": "2",
            "payout_methods": [
                { "id": "paypal", "title": "PayPal", "hint": "Почта PayPal <для перевода>", "check": "text", "min": "5", "enabled": true },
                { "id": "card", "title": "Карта", "hint": "", "check": "card", "enabled": false },
                { "id": "usdt_trc20", "title": "USDT", "hint": "Адрес TRC20", "check": "trc20", "enabled": true }
            ]
        }),
    )
    .await
    .unwrap();

    handle_update(&ctx, callback_update(3, 731, "x:referral")).await;
    assert!(
        last_buttons(&server).await.contains(&"ref:w".to_string()),
        "{:?}",
        last_buttons(&server).await
    );
    handle_update(&ctx, callback_update(4, 731, "ref:w")).await;
    assert_eq!(
        last_buttons(&server).await,
        ["ref:m:paypal", "ref:m:usdt_trc20", "x:referral"]
    );
    assert_eq!(&last_labels(&server).await[..2], ["PayPal", "USDT"]);

    handle_update(&ctx, callback_update(5, 731, "ref:m:card")).await;
    assert!(
        !last_text(&server).await.contains("Сколько вывести"),
        "{}",
        last_text(&server).await
    );

    handle_update(&ctx, callback_update(6, 731, "ref:m:paypal")).await;
    let text = last_text(&server).await;
    assert!(text.contains("Сколько вывести"), "{text}");
    assert!(text.contains("Минимум — $5.00"), "{text}");
    handle_update(&ctx, text_update(7, 731, "3")).await;
    let text = last_text(&server).await;
    assert!(text.contains("Почта PayPal &lt;для перевода&gt;"), "{text}");
    handle_update(&ctx, text_update(8, 731, "me@example.com")).await;
    let text = last_text(&server).await;
    assert!(text.contains("Минимальная сумма вывода — $5.00"), "{text}");

    handle_update(&ctx, callback_update(9, 731, "ref:m:usdt_trc20")).await;
    let text = last_text(&server).await;
    assert!(text.contains("Минимум — $2.00"), "{text}");
    handle_update(&ctx, text_update(10, 731, "3")).await;
    assert!(last_text(&server).await.contains("Адрес TRC20"));
    handle_update(&ctx, text_update(11, 731, "me@example.com")).await;
    assert!(
        last_text(&server)
            .await
            .contains("Реквизиты указаны неверно")
    );

    handle_update(&ctx, callback_update(12, 731, "ref:m:paypal")).await;
    handle_update(&ctx, text_update(13, 731, "6")).await;
    handle_update(&ctx, text_update(14, 731, " me@example.com ")).await;
    let text = last_text(&server).await;
    assert!(text.contains("принята"), "{text}");
    let overview = referral::overview(&services.module_context(), client.id)
        .await
        .unwrap();
    let request = &overview.withdrawals[0];
    assert_eq!(request.method, "paypal");
    assert_eq!(request.method_title, "PayPal");
    assert_eq!(request.details, "me@example.com");
    assert_eq!(request.amount, Money::new(600, Currency::Usd));
    db.cleanup().await;
}

#[tokio::test]
async fn экран_приглашения_называет_второй_и_третий_уровень() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    handle_update(&ctx, text_update(1, 741, "/start")).await;

    handle_update(&ctx, callback_update(2, 741, "x:referral")).await;
    let text = last_text(&server).await;
    assert!(
        text.contains(
            "Ваш процент с каждой оплаты:\n30% — друзья\n10% — их друзья\n10% — друзья их друзей\n"
        ),
        "{text}"
    );

    referral_config(
        &services,
        serde_json::json!({ "level2_percent": "5", "level3_percent": "0" }),
    )
    .await
    .unwrap();
    handle_update(&ctx, callback_update(3, 741, "x:referral")).await;
    let text = last_text(&server).await;
    assert!(text.contains("30% — друзья\n5% — их друзья\n"), "{text}");
    assert!(!text.contains("друзья их друзей"), "{text}");

    referral_config(
        &services,
        serde_json::json!({ "level2_percent": "0", "level3_percent": "7" }),
    )
    .await
    .unwrap();
    handle_update(&ctx, callback_update(4, 741, "x:referral")).await;
    let text = last_text(&server).await;
    assert!(!text.contains("— их друзья"), "{text}");
    assert!(
        text.contains("30% — друзья\n7% — друзья их друзей\n"),
        "{text}"
    );
    db.cleanup().await;
}

async fn wallet(services: &Services, client: ClientId, wallet: Wallet) -> i64 {
    let mut conn = services.store().conn().await.unwrap();
    conn.ledger()
        .balance(client, wallet, Currency::Usd)
        .await
        .unwrap()
        .minor
}

#[tokio::test]
async fn перевод_с_реферального_баланса_на_основной_из_бота() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    handle_update(&ctx, text_update(1, 751, "/start")).await;
    let client = client_of(&services, 751).await.unwrap();

    handle_update(&ctx, callback_update(2, 751, "x:referral")).await;
    assert!(!last_buttons(&server).await.contains(&"ref:t".to_string()));
    handle_update(&ctx, callback_update(3, 751, "ref:t")).await;
    assert!(
        last_text(&server)
            .await
            .contains("Переводить нечего: реферальный баланс пуст")
    );

    referral_money(&services, client.id, 1000).await;
    handle_update(&ctx, callback_update(4, 751, "bal")).await;
    let text = last_text(&server).await;
    assert!(
        text.contains("Реферальный баланс: $10.00 (его можно перевести сюда или вывести"),
        "{text}"
    );
    assert!(last_buttons(&server).await.contains(&"ref:t".to_string()));

    handle_update(&ctx, callback_update(5, 751, "x:referral")).await;
    let buttons = last_buttons(&server).await;
    let transfer_at = buttons.iter().position(|b| b == "ref:t").unwrap();
    let withdraw_at = buttons.iter().position(|b| b == "ref:w").unwrap();
    assert!(transfer_at < withdraw_at, "{buttons:?}");

    handle_update(&ctx, callback_update(6, 751, "ref:t")).await;
    let text = last_text(&server).await;
    assert!(
        text.contains("Сколько перевести на основной баланс? Свободно $10.00."),
        "{text}"
    );
    let first_all = last_buttons(&server).await[0].clone();
    assert!(first_all.starts_with("ref:ta:"), "{first_all}");
    assert_eq!(last_labels(&server).await[0], "Перевести всё — $10.00");

    handle_update(&ctx, text_update(7, 751, " 3,5$ ")).await;
    let text = last_text(&server).await;
    assert!(
        text.contains("Готово: $3.50 на основном балансе. Теперь там $3.50"),
        "{text}"
    );
    assert_eq!(wallet(&services, client.id, Wallet::Main).await, 350);
    assert_eq!(wallet(&services, client.id, Wallet::Referral).await, 650);

    handle_update(&ctx, callback_update(8, 751, &first_all)).await;
    assert!(last_text(&server).await.contains("Готово: $3.50"));
    assert_eq!(wallet(&services, client.id, Wallet::Main).await, 350);

    handle_update(&ctx, callback_update(9, 751, "ref:t")).await;
    handle_update(&ctx, text_update(10, 751, "100")).await;
    let text = last_text(&server).await;
    assert!(
        text.contains("На реферальном балансе $6.50, этого не хватает"),
        "{text}"
    );
    assert!(last_buttons(&server).await.contains(&"ref:t".to_string()));

    handle_update(&ctx, callback_update(11, 751, "ref:t")).await;
    let second_all = last_buttons(&server).await[0].clone();
    assert_ne!(second_all, first_all);
    handle_update(&ctx, callback_update(12, 751, &second_all)).await;
    handle_update(&ctx, callback_update(13, 751, &second_all)).await;
    let text = last_text(&server).await;
    assert!(
        text.contains("Готово: $6.50 на основном балансе. Теперь там $10.00"),
        "{text}"
    );
    assert_eq!(wallet(&services, client.id, Wallet::Main).await, 1000);
    assert_eq!(wallet(&services, client.id, Wallet::Referral).await, 0);

    handle_update(&ctx, callback_update(14, 751, "x:referral")).await;
    let text = last_text(&server).await;
    assert!(
        text.contains("Переведено на основной баланс: $10.00"),
        "{text}"
    );
    assert!(!last_buttons(&server).await.contains(&"ref:t".to_string()));
    db.cleanup().await;
}

#[tokio::test]
async fn банк_и_имя_спрашиваются_перед_номером_карты() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    handle_update(&ctx, text_update(1, 761, "/start")).await;
    let client = client_of(&services, 761).await.unwrap();
    referral_money(&services, client.id, 2000).await;
    referral_config(&services, serde_json::json!({ "card_recipient": true }))
        .await
        .unwrap();

    handle_update(&ctx, callback_update(2, 761, "ref:m:card")).await;
    handle_update(&ctx, text_update(3, 761, "5")).await;
    assert_eq!(
        last_text(&server).await,
        "В каком банке карта? Напишите название."
    );
    handle_update(&ctx, text_update(4, 761, "7")).await;
    let text = last_text(&server).await;
    assert!(text.starts_with("Укажите название банка."), "{text}");
    assert!(text.contains("В каком банке карта?"), "{text}");
    handle_update(&ctx, text_update(5, 761, "Банк <Пример>")).await;
    assert!(last_text(&server).await.contains("На чьё имя карта?"));
    handle_update(&ctx, text_update(6, 761, "Иван П.")).await;
    assert!(last_text(&server).await.contains("Номер карты, 16 цифр"));
    let dialog: serde_json::Value = {
        let mut conn = services.store().conn().await.unwrap();
        conn.bot_state().dialog(761).await.unwrap().unwrap()
    };
    assert_eq!(dialog["withdrawal"]["recipient"], "Иван П.");
    handle_update(&ctx, text_update(7, 761, "4111 1111 1111 1111")).await;
    let text = last_text(&server).await;
    assert!(text.contains("принята"), "{text}");
    assert!(
        text.ends_with("Куда: Банк &lt;Пример&gt;, Иван П., карта •• 1111"),
        "{text}"
    );
    assert!(!text.contains("4111"), "{text}");

    let overview = referral::overview(&services.module_context(), client.id)
        .await
        .unwrap();
    let request = &overview.withdrawals[0];
    assert_eq!(request.bank.as_deref(), Some("Банк <Пример>"));
    assert_eq!(request.recipient.as_deref(), Some("Иван П."));
    assert_eq!(request.details, "4111111111111111");
    let dialog = {
        let mut conn = services.store().conn().await.unwrap();
        conn.bot_state().dialog(761).await.unwrap()
    };
    assert!(
        !dialog.is_some_and(|d| d.to_string().contains("Иван")),
        "имя не должно оставаться в диалоге"
    );

    handle_update(&ctx, callback_update(8, 761, "x:referral")).await;
    let text = last_text(&server).await;
    assert!(
        text.contains("Куда: Банк &lt;Пример&gt;, Иван П., карта •• 1111"),
        "{text}"
    );

    handle_update(&ctx, callback_update(9, 761, "ref:m:usdt_trc20")).await;
    handle_update(&ctx, text_update(10, 761, "5")).await;
    assert!(last_text(&server).await.contains("Адрес кошелька TRC20"));
    db.cleanup().await;
}
