use super::auto::{self, RuleDraft, Trigger};
use super::auto_promo::{Personal, RulePromo, until};
use super::auto_promo_tests::{
    code_of, exec, fired, ids, lapse, module, now_of, plain_draft, queue, rule_draft, send, settle,
    states,
};
use super::tests::{
    FakeMail, FakeSender, admin, code, context_with, fast, fast_mail, json_of, mail_client, owner,
    spawn_engine, spawn_mail, tg_client,
};
use super::*;
use crate::registry::ModuleRegistry;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use sn_domain::access::AdminRole;
use sn_domain::client_discount::ClientDiscountDraft;
use sn_domain::ids::TariffId;
use sn_domain::money::{Currency, Money};
use sn_store::testing::test_store;
use sn_store::{DiscountSource, NewClientDiscount, Store};
use std::time::Instant;
use tower::ServiceExt;

#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
struct Given {
    id: i64,
    client_id: i64,
    percent: i16,
    once: bool,
    tariff_ids: Vec<i64>,
    ends_at: Option<DateTime<Utc>>,
    source: String,
    reason: Option<String>,
    revoked_at: Option<DateTime<Utc>>,
}

async fn given(store: &Store) -> Vec<Given> {
    let mut conn = store.conn().await.unwrap();
    sqlx::query_as(
        "SELECT id, client_id, percent, once, tariff_ids, ends_at, source, reason, revoked_at \
         FROM client_discounts WHERE source = 'auto' ORDER BY client_id, id",
    )
    .fetch_all(conn.conn())
    .await
    .unwrap()
}

async fn codes(store: &Store) -> i64 {
    let mut conn = store.conn().await.unwrap();
    sqlx::query_scalar("SELECT count(*) FROM promo_codes")
        .fetch_one(conn.conn())
        .await
        .unwrap()
}

fn own(percent: u16, once: bool, days: u16) -> RulePromo {
    RulePromo {
        percent,
        days,
        personal: Some(Personal { once }),
        ..RulePromo::default()
    }
}

fn draft(promo: RulePromo, channel: Channel) -> RuleDraft {
    RuleDraft {
        subject: (channel != Channel::Bot).then(|| "Скидка {discount}".to_string()),
        text: "Возвращайтесь".into(),
        promo: Some(promo),
        ..rule_draft(Trigger::Lapsed, 30, channel)
    }
}

async fn grant(
    store: &Store,
    client: ClientId,
    percent: u8,
    once: bool,
    tariffs: Vec<TariffId>,
    ends_at: Option<DateTime<Utc>>,
) -> i64 {
    let mut conn = store.conn().await.unwrap();
    conn.client_discounts()
        .create(&NewClientDiscount {
            client_id: client,
            draft: &ClientDiscountDraft {
                percent,
                once,
                payments: None,
                tariff_ids: tariffs,
                ends_at,
                reason: None,
            },
            source: DiscountSource::Admin,
            invited_by: None,
            request_id: None,
            created_by: None,
        })
        .await
        .unwrap()
        .discount
        .id
}

async fn spend(store: &Store, client: ClientId, discount: i64) {
    let mut conn = store.conn().await.unwrap();
    let order: i64 = sqlx::query_scalar(
        "INSERT INTO orders (client_id, kind, status, intent, quote, currency, total_minor, paid_at, fulfilled_at, created_at) \
         VALUES ($1, 'topup', 'fulfilled', '{}', '{}', 'USD', 500, now() - interval '40 days', now() - interval '40 days', \
             now() - interval '40 days') RETURNING id",
    )
    .bind(client.0)
    .fetch_one(conn.conn())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO client_discount_uses (discount_id, order_id, status, used_at) VALUES ($1, $2, 'used', now())",
    )
    .bind(discount)
    .bind(order)
    .execute(conn.conn())
    .await
    .unwrap();
}

#[tokio::test]
async fn личная_скидка_уходит_с_сообщением_и_появляется_у_клиента() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    module(store, "promo", false).await;
    let sender = FakeSender::new();
    let ctx = context_with(store, Some(sender.clone()), None);
    let now = now_of(store).await;
    let first = tg_client(store, 9001).await;
    let second = tg_client(store, 9002).await;
    for client in [first, second] {
        lapse(store, client, 30, now).await;
    }
    let rule = create_rule(&ctx, &draft(own(25, true, 7), Channel::Bot), None)
        .await
        .unwrap();
    assert!(rule.enabled);
    let report = auto::check(&ctx, now).await.unwrap();
    assert_eq!((report.cases, report.queued), (2, 2));
    assert!(given(store).await.is_empty());

    let before = now_of(store).await;
    send(&ctx, store, &sender).await;
    let after = now_of(store).await;
    let offset = ctx.core.core_settings().remna_offset();
    let ends = [until(before, 7, offset), until(after, 7, offset)];
    let list = given(store).await;
    assert_eq!(
        list.iter().map(|d| d.client_id).collect::<Vec<_>>(),
        ids(&[first, second])
    );
    for discount in &list {
        assert_eq!((discount.percent, discount.once), (25, true));
        assert!(discount.tariff_ids.is_empty());
        assert!(discount.ends_at.is_some_and(|at| ends.contains(&at)));
        assert_eq!(discount.reason.as_deref(), Some("Давно не покупал"));
        assert_eq!(discount.revoked_at, None);
    }
    assert_eq!(codes(store).await, 0);
    assert_eq!(sender.chats(), vec![9001, 9002]);
    for message in sender.sent() {
        assert!(
            message.html.starts_with(
                "Возвращайтесь\n\nУ вас личная скидка 25% на одну оплату подписки, действует до "
            ) && message.html.ends_with(". Она применится сама."),
            "{}",
            message.html
        );
    }
    auto::check(&ctx, now_of(store).await).await.unwrap();
    assert!(states(store).await.iter().all(|(_, state)| state == "sent"));
    let count = async || auto::rule(&ctx, rule.id).await.unwrap().promo_count;
    let shown = count().await;
    assert_eq!((shown.issued, shown.used), (2, 0));
    spend(store, first, list[0].id).await;
    let shown = count().await;
    assert_eq!((shown.issued, shown.used), (2, 1));
    db.cleanup().await;
}

#[tokio::test]
async fn скидка_без_срока_и_на_все_оплаты_не_заканчивается() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let sender = FakeSender::new();
    let ctx = context_with(store, Some(sender.clone()), None);
    let now = now_of(store).await;
    let client = tg_client(store, 9011).await;
    lapse(store, client, 30, now).await;
    create_rule(
        &ctx,
        &RuleDraft {
            text: "Ваша скидка — {discount}".into(),
            ..draft(own(10, false, 0), Channel::Bot)
        },
        None,
    )
    .await
    .unwrap();
    auto::check(&ctx, now).await.unwrap();
    send(&ctx, store, &sender).await;
    let list = given(store).await;
    assert_eq!(list.len(), 1);
    assert_eq!((list[0].once, list[0].ends_at), (false, None));
    assert_eq!(sender.sent()[0].html, "Ваша скидка — 10%");
    db.cleanup().await;
}

#[tokio::test]
async fn в_бот_и_на_почту_уходит_одна_и_та_же_скидка() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let sender = FakeSender::new();
    let mail = FakeMail::new();
    let ctx = context_with(store, Some(sender.clone()), Some(mail.clone()));
    let now = now_of(store).await;
    let client = mail_client(store, Some(9021), Some("both@example.com")).await;
    lapse(store, client, 30, now).await;
    create_rule(&ctx, &draft(own(20, true, 5), Channel::Both), None)
        .await
        .unwrap();
    auto::check(&ctx, now).await.unwrap();
    assert_eq!(auto::check(&ctx, now).await.unwrap().queued, 0);
    let bot = spawn_engine(&ctx, &sender, fast());
    let letters = spawn_mail(&ctx, &mail, fast_mail());
    settle(store).await;
    bot.stop().await;
    letters.stop().await;
    assert_eq!(given(store).await.len(), 1);
    assert_eq!(sender.chats(), vec![9021]);
    let mailed = mail.mailed();
    assert_eq!(mailed.len(), 1);
    assert_eq!(mailed[0].subject, "Скидка 20%");
    assert!(
        mailed[0].html.contains("личная скидка 20%"),
        "{}",
        mailed[0].html
    );
    db.cleanup().await;
}

#[tokio::test]
async fn не_дошедшая_скидка_отзывается() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let sender = FakeSender::new();
    let ctx = context_with(store, Some(sender.clone()), None);
    let now = now_of(store).await;
    let got = tg_client(store, 9031).await;
    let refused = tg_client(store, 9032).await;
    for client in [got, refused] {
        lapse(store, client, 30, now).await;
    }
    sender.answer(9032, vec![Delivery::Blocked("остановлен".into())]);
    let rule = create_rule(&ctx, &draft(own(20, false, 0), Channel::Bot), None)
        .await
        .unwrap();
    auto::check(&ctx, now).await.unwrap();
    send(&ctx, store, &sender).await;
    auto::check(&ctx, now).await.unwrap();
    let list = given(store).await;
    assert_eq!(
        list.iter()
            .map(|d| (d.client_id, d.revoked_at.is_some()))
            .collect::<Vec<_>>(),
        vec![(got.0, false), (refused.0, true)]
    );
    let shown = auto::rule(&ctx, rule.id).await.unwrap().promo_count;
    assert_eq!((shown.issued, shown.used), (1, 0));
    db.cleanup().await;
}

#[tokio::test]
async fn у_кого_скидка_не_меньше_тем_сообщение_не_уходит() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let sender = FakeSender::new();
    let ctx = context_with(store, Some(sender.clone()), None);
    let now = now_of(store).await;
    let mut clients = Vec::new();
    for chat in 9101..=9109 {
        let client = tg_client(store, chat).await;
        lapse(store, client, 30, now).await;
        clients.push(client);
    }
    let [
        same,
        bigger,
        smaller,
        narrow,
        spent,
        ending,
        revoked,
        once,
        none,
    ] = clients[..]
    else {
        unreachable!()
    };
    grant(store, same, 20, false, Vec::new(), None).await;
    grant(
        store,
        bigger,
        30,
        false,
        Vec::new(),
        Some(now + Span::days(60)),
    )
    .await;
    grant(store, smaller, 10, false, Vec::new(), None).await;
    grant(store, narrow, 50, false, vec![TariffId(1)], None).await;
    let used = grant(store, spent, 50, true, Vec::new(), None).await;
    spend(store, spent, used).await;
    grant(
        store,
        ending,
        50,
        false,
        Vec::new(),
        Some(now + Span::days(1)),
    )
    .await;
    let gone = grant(store, revoked, 50, false, Vec::new(), None).await;
    exec(
        store,
        "UPDATE client_discounts SET revoked_at = now() WHERE id = $1",
        gone,
    )
    .await;
    grant(store, once, 50, true, Vec::new(), None).await;

    let rule = create_rule(&ctx, &draft(own(20, false, 7), Channel::Bot), None)
        .await
        .unwrap();
    auto::check(&ctx, now).await.unwrap();
    let expected = ids(&[smaller, narrow, spent, ending, revoked, once, none]);
    assert_eq!(fired(store, rule.id).await, expected);
    grant(store, none, 40, false, Vec::new(), None).await;
    send(&ctx, store, &sender).await;
    assert_eq!(sender.chats(), vec![9103, 9104, 9105, 9106, 9107, 9108]);
    let skipped = queue(store)
        .await
        .into_iter()
        .find(|(client, ..)| *client == none.0)
        .unwrap();
    assert_eq!(
        skipped.3.as_deref(),
        Some("У клиента уже есть личная скидка не меньше")
    );
    db.cleanup().await;
}

#[tokio::test]
async fn промокод_не_уходит_если_личная_скидка_не_меньше() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let sender = FakeSender::new();
    let ctx = context_with(store, Some(sender.clone()), None);
    let now = now_of(store).await;
    let covered = tg_client(store, 9201).await;
    let smaller = tg_client(store, 9202).await;
    for client in [covered, smaller] {
        lapse(store, client, 30, now).await;
    }
    grant(store, covered, 20, true, Vec::new(), None).await;
    grant(store, smaller, 5, false, Vec::new(), None).await;
    create_rule(&ctx, &rule_draft(Trigger::Lapsed, 30, Channel::Bot), None)
        .await
        .unwrap();
    auto::check(&ctx, now).await.unwrap();
    send(&ctx, store, &sender).await;
    assert_eq!(sender.chats(), vec![9202]);
    assert_eq!(code_of(store, smaller).await.percent(), 20);
    db.cleanup().await;
}

#[tokio::test]
async fn вторая_скидка_не_раньше_чем_через_заданный_срок() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let sender = FakeSender::new();
    let ctx = context_with(store, Some(sender.clone()), None);
    let now = now_of(store).await;
    let client = tg_client(store, 9301).await;
    lapse(store, client, 30, now).await;
    create_rule(&ctx, &draft(own(20, false, 0), Channel::Bot), None)
        .await
        .unwrap();
    let code_rule = create_rule(
        &ctx,
        &RuleDraft {
            amount: 33,
            promo: Some(RulePromo {
                percent: 40,
                repeat_days: 2,
                ..RulePromo::default()
            }),
            ..rule_draft(Trigger::Lapsed, 33, Channel::Bot)
        },
        None,
    )
    .await
    .unwrap();
    auto::check(&ctx, now).await.unwrap();
    send(&ctx, store, &sender).await;
    assert_eq!(given(store).await.len(), 1);
    auto::check(&ctx, now).await.unwrap();

    let soon = now + Span::days(3) + Span::hours(1);
    assert_eq!(auto::check(&ctx, soon).await.unwrap().queued, 1);
    assert_eq!(fired(store, code_rule.id).await, vec![client.0]);
    db.cleanup().await;
}

#[tokio::test]
async fn смена_вида_скидки_не_раздаёт_прежнюю() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let sender = FakeSender::new();
    let ctx = context_with(store, Some(sender.clone()), None);
    let now = now_of(store).await;
    let first = tg_client(store, 9401).await;
    lapse(store, first, 30, now).await;
    let rule = create_rule(&ctx, &draft(own(20, true, 7), Channel::Bot), None)
        .await
        .unwrap();
    assert_eq!(auto::check(&ctx, now).await.unwrap().queued, 1);
    let with_code = RuleDraft {
        promo: Some(RulePromo::default()),
        ..draft(own(20, true, 7), Channel::Bot)
    };
    let changed = update_rule(&ctx, rule.id, &with_code, None).await.unwrap();
    assert_eq!(changed.promo, Some(RulePromo::default()));
    let second = tg_client(store, 9402).await;
    lapse(store, second, 30, now).await;
    assert_eq!(auto::check(&ctx, now).await.unwrap().queued, 1);
    let batches: i64 = {
        let mut conn = store.conn().await.unwrap();
        sqlx::query_scalar("SELECT count(*) FROM broadcasts WHERE rule_id = $1")
            .bind(rule.id)
            .fetch_one(conn.conn())
            .await
            .unwrap()
    };
    assert_eq!(batches, 2);
    send(&ctx, store, &sender).await;
    assert_eq!(sender.chats(), vec![9402]);
    assert!(given(store).await.is_empty());
    let skipped = queue(store)
        .await
        .into_iter()
        .find(|(client, ..)| *client == first.0)
        .unwrap();
    assert_eq!(
        skipped.3.as_deref(),
        Some("Личная скидка в правиле выключена до отправки")
    );
    db.cleanup().await;
}

#[tokio::test]
async fn модуль_промокодов_не_останавливает_личные_скидки() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let sender = FakeSender::new();
    let ctx = context_with(store, Some(sender.clone()), None);
    let now = now_of(store).await;
    let coded = tg_client(store, 9501).await;
    let own_client = tg_client(store, 9502).await;
    lapse(store, coded, 30, now).await;
    lapse(store, own_client, 40, now).await;
    create_rule(&ctx, &rule_draft(Trigger::Lapsed, 30, Channel::Bot), None)
        .await
        .unwrap();
    create_rule(
        &ctx,
        &RuleDraft {
            amount: 40,
            ..draft(own(20, true, 7), Channel::Bot)
        },
        None,
    )
    .await
    .unwrap();
    assert_eq!(auto::check(&ctx, now).await.unwrap().queued, 2);
    module(store, "promo", false).await;
    let engine = spawn_engine(&ctx, &sender, fast());
    let started = Instant::now();
    while sender.sent().is_empty() {
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "скидка не ушла"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    engine.stop().await;
    assert_eq!(sender.chats(), vec![9502]);
    assert_eq!(given(store).await.len(), 1);
    module(store, "promo", true).await;
    send(&ctx, store, &sender).await;
    assert_eq!(sender.chats(), vec![9501, 9502]);
    db.cleanup().await;
}

#[tokio::test]
async fn настройки_личной_скидки_сохраняются_и_проверяются() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let ctx = context_with(store, Some(FakeSender::new()), None);
    let promo = own(35, false, 0);
    let rule = create_rule(&ctx, &draft(promo, Channel::Bot), None)
        .await
        .unwrap();
    assert_eq!(rule.promo, Some(promo));
    let noted: serde_json::Value = {
        let mut conn = store.conn().await.unwrap();
        sqlx::query_scalar("SELECT details FROM audit_log WHERE action = 'broadcast.auto_created'")
            .fetch_one(conn.conn())
            .await
            .unwrap()
    };
    assert_eq!(noted["personal_percent"], 35);
    assert_eq!(noted["personal_once"], false);
    assert!(noted["personal_days"].is_null() && noted["promo_percent"].is_null());
    let item = auto::rules(&ctx).await.unwrap().remove(0);
    assert_eq!(item.promo, Some(promo));
    let off = update_rule(&ctx, rule.id, &plain_draft(Trigger::Lapsed, 30), None)
        .await
        .unwrap();
    assert_eq!(off.promo, None);

    for wrong in [
        own(0, true, 7),
        own(91, true, 7),
        own(20, true, 91),
        RulePromo {
            repeat_days: 0,
            ..own(20, true, 7)
        },
        RulePromo {
            amount: Some(Money::new(500, Currency::Usd)),
            ..own(20, true, 7)
        },
    ] {
        assert_eq!(
            code(
                create_rule(&ctx, &draft(wrong, Channel::Bot), None)
                    .await
                    .unwrap_err()
            ),
            "broadcast.invalid",
            "{wrong:?}"
        );
    }
    for (promo, text, says) in [
        (own(20, true, 7), "Код {promo}", "Уберите {promo}"),
        (own(20, true, 0), "Скидка {until}", "Уберите {until}"),
    ] {
        let err = create_rule(
            &ctx,
            &RuleDraft {
                text: text.into(),
                ..draft(promo, Channel::Bot)
            },
            None,
        )
        .await
        .unwrap_err()
        .to_string();
        assert!(err.contains(says), "{err}");
    }
    let heavy = RuleDraft {
        text: "я".repeat(4060),
        ..draft(own(20, true, 7), Channel::Bot)
    };
    let err = create_rule(&ctx, &heavy, None)
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("Вместе со скидкой"), "{err}");
    db.cleanup().await;
}

#[tokio::test]
async fn проверка_на_себе_не_выдаёт_личную_скидку() {
    let Some(db) = test_store().await else {
        return;
    };
    owner(&db).await;
    let store = &db.store;
    let sender = FakeSender::new();
    let ctx = context_with(store, Some(sender.clone()), None);
    let me = tg_client(store, 9601).await;
    let registry = Arc::new(ModuleRegistry::new(crate::catalog::all()).unwrap());
    let router = registry.admin_router(ctx.clone());
    let test = |text: &str, promo: serde_json::Value| {
        Request::builder()
            .method("POST")
            .uri("/broadcast/test")
            .extension(admin(AdminRole::Admin))
            .header("content-type", "application/json")
            .body(Body::from(
                serde_json::json!({ "client_id": me.0, "text": text, "promo": promo }).to_string(),
            ))
            .unwrap()
    };
    let promo = serde_json::json!({ "percent": 30, "days": 0, "personal": { "once": true } });
    let sent = router
        .clone()
        .oneshot(test("Привет", promo.clone()))
        .await
        .unwrap();
    assert_eq!(sent.status(), StatusCode::OK);
    assert_eq!(
        sender.sent()[0].html,
        "Привет\n\nУ вас личная скидка 30% на одну оплату подписки. Она применится сама."
    );
    let wrong = router.oneshot(test("Код {promo}", promo)).await.unwrap();
    assert_eq!(wrong.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(json_of(wrong).await.to_string().contains("Уберите {promo}"));
    assert!(given(store).await.is_empty());
    db.cleanup().await;
}
