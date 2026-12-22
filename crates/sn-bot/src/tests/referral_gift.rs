use super::*;
use sn_domain::bot_content::Content;
use sn_domain::client::{Languages, Locale};
use sn_domain::ids::ClientId;
use sn_domain::ledger::{LedgerKind, NewLedgerEntry, Wallet};
use sn_domain::money::{Currency, Money};
use sn_modules::catalog::referral::terms::{self, TermsDraft};

async fn model(services: &Services, draft: serde_json::Value) {
    let draft: TermsDraft = serde_json::from_value(draft).unwrap();
    let mut tx = services.store().begin().await.unwrap();
    terms::save(&mut tx, &draft, None).await.unwrap();
    tx.commit().await.unwrap();
}

async fn money(services: &Services, client: ClientId, minor: i64, key: &str) {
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
            idempotency_key: Some(format!("test:{key}:{}", client.0)),
        })
        .await
        .unwrap();
    tx.commit().await.unwrap();
}

async fn screen(ctx: &BotCtx, server: &MockServer, update: i64, chat: i64) -> String {
    handle_update(ctx, callback_update(update, chat, "x:referral")).await;
    last_text(server)
        .await
        .lines()
        .filter(|line| !line.starts_with("<code>"))
        .collect::<Vec<_>>()
        .join("\n")
}

const PERCENTS: &str = "<b>Пригласить друга</b>\n\
    Ваш процент с каждой оплаты:\n\
    30% — друзья\n\
    10% — их друзья\n\
    10% — друзья их друзей\n\
    \n\
    Приглашено: 0\n\
    Заработано: $0.00\n\
    На реферальном балансе: $0.00";

#[tokio::test]
async fn экран_с_процентами_не_меняется_и_возвращается_после_подарка() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    handle_update(&ctx, text_update(1, 761, "/start")).await;
    assert_eq!(screen(&ctx, &server, 2, 761).await, PERCENTS);
    let buttons = last_labels(&server).await;
    model(&services, serde_json::json!({ "model": "gift" })).await;
    assert_ne!(screen(&ctx, &server, 3, 761).await, PERCENTS);
    model(&services, serde_json::json!({ "model": "percent" })).await;
    assert_eq!(screen(&ctx, &server, 4, 761).await, PERCENTS);
    assert_eq!(last_labels(&server).await, buttons);
    db.cleanup().await;
}

#[tokio::test]
async fn экран_с_подарком_называет_условия_и_прячет_деньги() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    handle_update(&ctx, text_update(1, 762, "/start")).await;
    let client = client_of(&services, 762).await.unwrap();
    model(
        &services,
        serde_json::json!({ "model": "gift", "gift": { "kind": "days", "days": 30 } }),
    )
    .await;
    assert_eq!(
        screen(&ctx, &server, 2, 762).await,
        "<b>Пригласить друга</b>\n\
         За первую оплату друга вы получите 30\u{a0}дней к подписке.\n\
         Если друг оплатит с промокодом, подарка не будет.\n\
         \n\
         Приглашено: 0\n\
         Получено подарков: 0"
    );
    assert!(!last_buttons(&server).await.contains(&"ref:t".to_string()));
    assert!(!last_buttons(&server).await.contains(&"ref:w".to_string()));

    model(
        &services,
        serde_json::json!({
            "model": "gift",
            "skip_promo": false,
            "gift": {
                "kind": "custom", "name": "Свой <тариф>", "days": 14, "devices": 2,
                "squads": [uuid::Uuid::from_u128(1)]
            }
        }),
    )
    .await;
    money(&services, client.id, 500, "gift").await;
    assert_eq!(
        screen(&ctx, &server, 3, 762).await,
        "<b>Пригласить друга</b>\n\
         За первую оплату друга вы получите «Свой &lt;тариф&gt;» на 14\u{a0}дней.\n\
         \n\
         Приглашено: 0\n\
         Получено подарков: 0\n\
         На реферальном балансе: $5.00"
    );
    for expected in ["ref:t", "ref:w"] {
        assert!(
            last_buttons(&server).await.contains(&expected.to_string()),
            "{expected}"
        );
    }

    let request = referral::request_withdrawal(
        &services.module_context(),
        client.id,
        &referral::WithdrawalRequest {
            amount: "5".into(),
            method: "sbp".into(),
            details: "+79161234567".into(),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let text = screen(&ctx, &server, 4, 762).await;
    assert!(text.contains("На реферальном балансе: $0.00"), "{text}");
    assert!(
        text.contains(&format!("Заявка №{} на $5.00", request.id)),
        "{text}"
    );
    assert!(!last_buttons(&server).await.contains(&"ref:t".to_string()));
    db.cleanup().await;
}

#[tokio::test]
async fn полученные_и_ждущие_подарки_видны_на_экране() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    handle_update(&ctx, text_update(1, 763, "/start")).await;
    let referrer = client_of(&services, 763).await.unwrap();
    for id in [764, 765, 766] {
        handle_update(&ctx, text_update(id, id, "/start")).await;
    }
    let mut friends = Vec::new();
    for id in [764, 765, 766] {
        friends.push(client_of(&services, id).await.unwrap().id);
    }
    for (friend, status) in friends.iter().zip(["issued", "waiting", "failed"]) {
        let mut conn = db.store.conn().await.unwrap();
        sqlx::query(
            "WITH o AS (INSERT INTO orders (client_id, kind, status, intent, quote, currency, total_minor) \
               VALUES ($1, 'new', 'paid', '{}', '{}', 'USD', 100) RETURNING id), \
             p AS (INSERT INTO payments (order_id, client_id, provider, amount_minor, currency, status, paid_at) \
               SELECT id, $1, 'cryptopay', 100, 'USD', 'paid', now() FROM o RETURNING id) \
             INSERT INTO referral_rewards (referral_id, referrer_id, payment_id, gift, days, status) \
             SELECT $1, $2, id, '{\"kind\": \"days\", \"days\": 30}', 30, $3 FROM p",
        )
        .bind(friend.0)
        .bind(referrer.id.0)
        .bind(status)
        .execute(conn.conn())
        .await
        .unwrap();
    }
    assert_eq!(screen(&ctx, &server, 10, 763).await, PERCENTS);
    model(&services, serde_json::json!({ "model": "gift" })).await;
    let text = screen(&ctx, &server, 11, 763).await;
    assert!(
        text.ends_with("Приглашено: 0\nПолучено подарков: 1\nЖдут выдачи: 2"),
        "{text}"
    );
    db.cleanup().await;
}

#[tokio::test]
async fn экран_с_подарком_на_английском() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    let (owner, _) = services
        .auth()
        .upsert_owner("owner@example.com", "очень-надёжный-пароль")
        .await
        .unwrap();
    services
        .settings_ops()
        .update_languages(
            &Languages {
                english: true,
                default: Locale::En,
            },
            owner,
        )
        .await
        .unwrap();
    model(&services, serde_json::json!({ "model": "gift" })).await;
    let english = |id: i64, data: Option<&str>| -> Update {
        let from = serde_json::json!({
            "id": 767, "is_bot": false, "first_name": "Ann", "language_code": "en"
        });
        let message = serde_json::json!({
            "message_id": id, "from": from, "chat": {"id": 767, "type": "private"}, "date": 1, "text": "/start"
        });
        serde_json::from_value(match data {
            None => serde_json::json!({ "update_id": id, "message": message }),
            Some(data) => serde_json::json!({
                "update_id": id,
                "callback_query": { "id": format!("cb{id}"), "from": from, "data": data, "message": message }
            }),
        })
        .unwrap()
    };
    handle_update(&ctx, english(1, None)).await;
    handle_update(&ctx, english(2, Some("x:referral"))).await;
    let text = last_text(&server).await;
    assert!(
        text.starts_with(
            "<b>Invite a friend</b>\n\
             When a friend pays for the first time, you get 30\u{a0}days of subscription.\n\
             There is no gift if the friend pays with a promo code.\n"
        ),
        "{text}"
    );
    assert!(
        text.ends_with("\n\nInvited: 0\nGifts received: 0"),
        "{text}"
    );
    db.cleanup().await;
}

#[test]
fn уведомления_о_подарке_называют_дни_или_тариф() {
    let utc = chrono::FixedOffset::east_opt(0).unwrap();
    let shown = |template: &str, params: serde_json::Value| {
        notify::render(&Content::default(), template, &params, utc)
    };
    let days = shown(
        referral::TEMPLATE_REWARD,
        serde_json::json!({ "days": 21, "plan": null }),
    )
    .unwrap();
    assert_eq!(
        days.text,
        "Приглашённый друг оплатил подписку. Ваш подарок: 21\u{a0}день к подписке."
    );
    let plan = shown(
        referral::TEMPLATE_REWARD,
        serde_json::json!({ "days": 30, "plan": "Премиум & Ко" }),
    )
    .unwrap();
    assert_eq!(
        plan.text,
        "Приглашённый друг оплатил подписку. Ваш подарок: «Премиум &amp; Ко» на 30\u{a0}дней."
    );
    let waiting = shown(
        referral::TEMPLATE_REWARD_WAITING,
        serde_json::json!({ "days": 30, "plan": null }),
    )
    .unwrap();
    assert!(
        waiting
            .text
            .ends_with("Дни добавятся, как только у вас появится подписка."),
        "{}",
        waiting.text
    );
    assert!(shown(referral::TEMPLATE_REWARD, serde_json::json!({})).is_none());
}

#[tokio::test]
async fn экран_называет_первые_оплаты_и_бонус_друга() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    handle_update(&ctx, text_update(1, 771, "/start")).await;
    model(
        &services,
        serde_json::json!({
            "model": "percent", "first": { "percent": 50, "payments": 1 },
            "friend": { "kind": "percent", "percent": 20, "payments": 3 }
        }),
    )
    .await;
    assert_eq!(
        screen(&ctx, &server, 2, 771).await,
        "<b>Пригласить друга</b>\n\
         Ваш процент:\n\
         50% — первая оплата друга\n\
         30% — следующие оплаты друга\n\
         10% — их друзья\n\
         10% — друзья их друзей\n\
         Друг получит 20% на баланс с каждой из первых 3 оплат.\n\
         \n\
         Приглашено: 0\n\
         Заработано: $0.00\n\
         На реферальном балансе: $0.00"
    );
    let code = {
        let mut conn = services.store().conn().await.unwrap();
        let referrer: i64 = sqlx::query_scalar("SELECT client_id FROM referral_codes LIMIT 1")
            .fetch_one(conn.conn())
            .await
            .unwrap();
        referral::ensure_code(&mut conn, ClientId(referrer))
            .await
            .unwrap()
    };
    handle_update(&ctx, text_update(3, 772, &format!("/start ref_{code}"))).await;
    let menu = last_text(&server).await;
    assert!(
        menu.contains("Бонус за приглашение: 20% на баланс с каждой из следующих 3 оплат."),
        "{menu}"
    );
    handle_update(&ctx, callback_update(5, 771, "menu")).await;
    let menu = last_text(&server).await;
    assert!(!menu.contains("Бонус за приглашение"), "{menu}");
    db.cleanup().await;
}

#[test]
fn уведомления_о_бонусе_за_приглашение() {
    let utc = chrono::FixedOffset::east_opt(0).unwrap();
    let shown = |template: &str, params: serde_json::Value| {
        notify::render(&Content::default(), template, &params, utc).map(|shown| shown.text)
    };
    assert_eq!(
        shown(
            referral::TEMPLATE_WELCOME,
            serde_json::json!({ "amount": "100 ₽", "left": 2 }),
        )
        .unwrap()
        .replace('\u{a0}', " "),
        "Бонус за приглашение: 100 ₽ на баланс.\nС бонусом ещё 2 оплаты."
    );
    assert_eq!(
        shown(
            referral::TEMPLATE_WELCOME,
            serde_json::json!({ "amount": "100 ₽", "left": 0 }),
        )
        .unwrap(),
        "Бонус за приглашение: 100 ₽ на баланс."
    );
    assert_eq!(
        shown(
            referral::TEMPLATE_WELCOME_DAYS,
            serde_json::json!({ "days": 7, "plan": null }),
        )
        .unwrap()
        .replace('\u{a0}', " "),
        "Бонус за приглашение: 7 дней к подписке."
    );
}
