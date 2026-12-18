use super::auto::{self, Localized, Rule, RuleDraft, Trigger, Unit};
use super::auto_promo::{Personal, RulePromo};
use super::auto_promo_tests::{
    code_of, exec, exec_at, module, now_of, paid_order, queue, send, states,
};
use super::auto_tariff::{About, Parts, example, fitted, html, plain, sample};
use super::site::{self, RuleShow};
use super::site_tests::{news, rows, texts_for};
use super::tests::{
    FakeMail, FakeSender, admin, code, context_with, fast_mail, json_of, mail_client, owner, png,
    spawn_mail, tg_client, variants_context,
};
use super::*;
use crate::catalog::testing;
use crate::registry::ModuleRegistry;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use sn_domain::access::AdminRole;
use sn_domain::bot_content::escape;
use sn_store::Store;
use sn_store::testing::test_store;
use tower::ServiceExt;

const FIRST: &str = "🌿 Первый";
const SECOND: &str = "🌋 Второй";

async fn tariff(store: &Store, name: &str) -> i64 {
    let mut conn = store.conn().await.unwrap();
    let category: i64 =
        sqlx::query_scalar("INSERT INTO tariff_categories (name) VALUES ('Обычные') RETURNING id")
            .fetch_one(conn.conn())
            .await
            .unwrap();
    sqlx::query_scalar(
        "INSERT INTO tariffs (category_id, name, extra_devices_enabled, extra_devices_max) \
         VALUES ($1, $2, true, 5) RETURNING id",
    )
    .bind(category)
    .bind(name)
    .fetch_one(conn.conn())
    .await
    .unwrap()
}

async fn sub(
    store: &Store,
    client: ClientId,
    kind: &str,
    tariff: Option<i64>,
    expire_at: DateTime<Utc>,
) -> i64 {
    let mut conn = store.conn().await.unwrap();
    sqlx::query_scalar(
        "INSERT INTO subscriptions (client_id, kind, tariff_id, expire_at, first_connected_at) \
         VALUES ($1, $2, $3, $4, now()) RETURNING id",
    )
    .bind(client.0)
    .bind(kind)
    .bind(tariff)
    .bind(expire_at)
    .fetch_one(conn.conn())
    .await
    .unwrap()
}

async fn order(
    store: &Store,
    client: ClientId,
    subscription: Option<i64>,
    kind: &str,
    intent: serde_json::Value,
    created_at: DateTime<Utc>,
    paid_at: Option<DateTime<Utc>>,
) {
    let mut conn = store.conn().await.unwrap();
    sqlx::query(
        "INSERT INTO orders (client_id, subscription_id, kind, status, intent, quote, currency, total_minor, \
         created_at, paid_at, fulfilled_at) \
         VALUES ($1, $2, $3, CASE WHEN $6 IS NULL THEN 'pending' ELSE 'fulfilled' END, $4, '{}', 'USD', 500, \
         $5, $6, $6)",
    )
    .bind(client.0)
    .bind(subscription)
    .bind(kind)
    .bind(intent)
    .bind(created_at)
    .bind(paid_at)
    .execute(conn.conn())
    .await
    .unwrap();
}

async fn set(store: &Store, sql: &str, id: i64) {
    exec(store, sql, id).await;
}

fn named(trigger: Trigger, amount: u16, channel: Channel) -> RuleDraft {
    RuleDraft {
        trigger,
        amount,
        unit: Unit::Days,
        percent: None,
        with_autorenew: false,
        channel,
        subject: (channel != Channel::Bot).then(|| "О тарифе {tariff}".to_string()),
        text: "Ваш тариф: <b>{tariff}</b>".into(),
        image_id: None,
        poster_id: None,
        buttons: Vec::new(),
        en: None,
        enabled: true,
        audience: None,
        promo: None,
        site: None,
    }
}

fn soon(channel: Channel) -> RuleDraft {
    named(Trigger::Expiring, 3, channel)
}

async fn made(ctx: &ModuleContext, draft: &RuleDraft) -> Rule {
    create_rule(ctx, draft, None).await.unwrap()
}

fn texts_to(sender: &FakeSender, chat: i64) -> Vec<String> {
    let mut texts: Vec<String> = sender
        .sent()
        .into_iter()
        .filter(|sent| sent.chat == chat)
        .map(|sent| sent.html)
        .collect();
    texts.sort();
    texts
}

fn both() -> Vec<String> {
    let mut texts: Vec<String> = [FIRST, SECOND]
        .into_iter()
        .map(|name| format!("Ваш тариф: <b>{name}</b>"))
        .collect();
    texts.sort();
    texts
}

async fn english(store: &Store, client: ClientId) {
    let mut conn = store.conn().await.unwrap();
    conn.settings()
        .set(
            sn_domain::settings::keys::LANGUAGES,
            &serde_json::json!({ "english": true, "default": "ru" }),
            None,
        )
        .await
        .unwrap();
    drop(conn);
    exec(
        store,
        "UPDATE clients SET locale = 'en' WHERE id = $1",
        client.0,
    )
    .await;
}

async fn pair(store: &Store, client: ClientId, now: DateTime<Utc>) -> (i64, i64) {
    let first = tariff(store, FIRST).await;
    let second = tariff(store, SECOND).await;
    (
        sub(
            store,
            client,
            "paid",
            Some(first),
            now + Span::days(3) - Span::hours(1),
        )
        .await,
        sub(
            store,
            client,
            "paid",
            Some(second),
            now + Span::days(3) - Span::hours(2),
        )
        .await,
    )
}

async fn case_for(
    store: &Store,
    trigger: Trigger,
    client: ClientId,
    tariff: i64,
    now: DateTime<Utc>,
) -> RuleDraft {
    let past = now - Span::days(1) - Span::hours(1);
    let later = now + Span::days(20);
    let intent = serde_json::json!({ "type": "subscription", "tariff_id": tariff, "period_id": 1,
        "extra_devices": 0, "target": null });
    let mut draft = named(trigger, 1, Channel::Both);
    match trigger {
        Trigger::Expiring => {
            sub(store, client, "paid", Some(tariff), now + Span::hours(23)).await;
        }
        Trigger::TrialExpiring => {
            sub(store, client, "trial", Some(tariff), now + Span::hours(23)).await;
        }
        Trigger::Expired => {
            sub(store, client, "paid", Some(tariff), past).await;
        }
        Trigger::TrialEnded => {
            sub(store, client, "trial", Some(tariff), past).await;
        }
        Trigger::Lapsed => {
            draft.amount = 30;
            let ended = now - Span::days(30) - Span::hours(2);
            sub(store, client, "paid", Some(tariff), ended).await;
        }
        Trigger::NotConnected => {
            let id = sub(store, client, "paid", Some(tariff), later).await;
            set(
                store,
                "UPDATE subscriptions SET first_connected_at = NULL WHERE id = $1",
                id,
            )
            .await;
            order(store, client, Some(id), "new", intent, past, Some(past)).await;
        }
        Trigger::TrialNotConnected => {
            let id = sub(store, client, "trial", Some(tariff), later).await;
            exec_at(
                store,
                "UPDATE subscriptions SET first_connected_at = NULL, created_at = $2, synced_at = now() \
                 WHERE id = $1",
                id,
                past,
            )
            .await;
        }
        Trigger::UnpaidOrder => {
            order(store, client, None, "new", intent, past, None).await;
        }
        Trigger::FirstPurchase => {
            let id = sub(store, client, "paid", Some(tariff), later).await;
            let created = past - Span::minutes(5);
            order(store, client, Some(id), "new", intent, created, Some(past)).await;
        }
        Trigger::Idle => {
            draft.amount = 7;
            let id = sub(store, client, "paid", Some(tariff), later).await;
            exec_at(
                store,
                "UPDATE subscriptions SET online_at = $2, synced_at = now() WHERE id = $1",
                id,
                now - Span::days(7) - Span::hours(2),
            )
            .await;
        }
        Trigger::DevicesFull => {
            let id = sub(store, client, "paid", Some(tariff), later).await;
            set(
                store,
                "UPDATE subscriptions SET hwid_limit = 3, devices_count = 3 WHERE id = $1",
                id,
            )
            .await;
        }
        Trigger::TrafficLow => {
            draft.percent = Some(80);
            let id = sub(store, client, "paid", Some(tariff), later).await;
            set(
                store,
                "UPDATE subscriptions SET traffic_limit_bytes = 100, traffic_used_bytes = 90 WHERE id = $1",
                id,
            )
            .await;
        }
        Trigger::NoPurchase | Trigger::NoSubscription => unreachable!(),
    }
    draft
}

#[tokio::test]
async fn у_каждого_события_с_подпиской_название_доходит_в_бот_на_почту_и_на_сайт() {
    for (index, trigger) in Trigger::ALL
        .into_iter()
        .filter(|trigger| trigger.has_tariff())
        .enumerate()
    {
        let Some(db) = test_store().await else {
            return;
        };
        let store = &db.store;
        let sender = FakeSender::new();
        let mail = FakeMail::new();
        let ctx = context_with(store, Some(sender.clone()), Some(mail.clone()));
        site::switch(&ctx, true, None).await.unwrap();
        let now = now_of(store).await;
        let name = format!("🚀 Тариф & <{index}>");
        let tariff = tariff(store, &name).await;
        let chat = 31_000 + i64::try_from(index).unwrap();
        let reader = mail_client(store, Some(chat), Some("reader@example.com")).await;
        let silent = testing::client(store).await;
        case_for(store, trigger, reader, tariff, now).await;
        let draft = case_for(store, trigger, silent, tariff, now).await;
        let rule = made(&ctx, &draft).await;
        let report = auto::check(&ctx, now).await.unwrap();
        assert_eq!((report.cases, report.queued), (2, 1), "{trigger:?}");
        let letters = spawn_mail(&ctx, &mail, fast_mail());
        send(&ctx, store, &sender).await;
        letters.stop().await;

        let text = format!("Ваш тариф: <b>{}</b>", escape(&name));
        assert_eq!(texts_to(&sender, chat), vec![text.clone()], "{trigger:?}");
        let mailed = mail.mailed();
        assert_eq!(mailed.len(), 1, "{trigger:?}");
        assert_eq!(mailed[0].subject, format!("О тарифе {name}"));
        assert!(mailed[0].html.contains(&escape(&name)), "{trigger:?}");
        assert!(mailed[0].text.contains(&name), "{trigger:?}");
        for client in [reader, silent] {
            assert_eq!(
                texts_for(&ctx, client).await,
                vec![text.clone()],
                "{trigger:?}"
            );
        }
        let rule = auto::rule(&ctx, rule.id).await.unwrap();
        assert_eq!(rule.stats.progress.sent, 2, "{trigger:?}");
        db.cleanup().await;
    }
}

#[tokio::test]
async fn про_вторую_подписку_приходит_своё_сообщение_и_вместе_и_позже_в_тот_же_день() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let sender = FakeSender::new();
    let mail = FakeMail::new();
    let ctx = context_with(store, Some(sender.clone()), Some(mail.clone()));
    site::switch(&ctx, true, None).await.unwrap();
    let now = now_of(store).await;
    let together = mail_client(store, Some(32_001), Some("two@example.com")).await;
    pair(store, together, now).await;
    let apart = tg_client(store, 32_002).await;
    let silent = testing::client(store).await;
    pair(store, silent, now).await;
    let first = tariff(store, FIRST).await;
    let second = tariff(store, SECOND).await;
    sub(
        store,
        apart,
        "paid",
        Some(first),
        now + Span::days(3) - Span::hours(1),
    )
    .await;

    let rule = made(&ctx, &soon(Channel::Both)).await;
    let report = auto::check(&ctx, now).await.unwrap();
    assert_eq!((report.cases, report.queued), (5, 3));
    let letters = spawn_mail(&ctx, &mail, fast_mail());
    send(&ctx, store, &sender).await;
    assert_eq!(texts_to(&sender, 32_002).len(), 1);

    sub(
        store,
        apart,
        "paid",
        Some(second),
        now + Span::days(3) - Span::hours(3),
    )
    .await;
    let report = auto::check(&ctx, now).await.unwrap();
    assert_eq!((report.cases, report.queued), (1, 1));
    assert_eq!(auto::check(&ctx, now).await.unwrap().cases, 0);
    send(&ctx, store, &sender).await;
    letters.stop().await;

    for chat in [32_001, 32_002] {
        assert_eq!(texts_to(&sender, chat), both());
    }
    let mut subjects: Vec<String> = mail.mailed().into_iter().map(|m| m.subject).collect();
    subjects.sort();
    let mut wanted = vec![format!("О тарифе {FIRST}"), format!("О тарифе {SECOND}")];
    wanted.sort();
    assert_eq!(subjects, wanted);
    for client in [together, apart, silent] {
        let mut seen = texts_for(&ctx, client).await;
        seen.sort();
        assert_eq!(seen, both());
    }

    let rule = auto::rule(&ctx, rule.id).await.unwrap();
    assert_eq!(rule.stats.cases, 6);
    assert_eq!(rule.stats.unreachable, 2);
    assert_eq!(rule.stats.progress.sent, 6);
    assert_eq!(rule.stats.progress.total, 6);
    db.cleanup().await;
}

#[tokio::test]
async fn без_подстановки_клиент_с_двумя_подписками_получает_одно_сообщение() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let sender = FakeSender::new();
    let ctx = context_with(store, Some(sender.clone()), None);
    site::switch(&ctx, true, None).await.unwrap();
    let now = now_of(store).await;
    let client = tg_client(store, 32_101).await;
    pair(store, client, now).await;
    let draft = RuleDraft {
        text: "Подписка скоро закончится".into(),
        ..soon(Channel::Bot)
    };
    made(&ctx, &draft).await;
    let report = auto::check(&ctx, now).await.unwrap();
    assert_eq!((report.cases, report.queued), (2, 2));
    send(&ctx, store, &sender).await;
    assert_eq!(texts_to(&sender, 32_101), vec!["Подписка скоро закончится"]);
    assert_eq!(
        texts_for(&ctx, client).await,
        vec!["Подписка скоро закончится"]
    );
    assert_eq!(rows(store, "auto_broadcast_tariffs").await, 0);
    assert_eq!(rows(store, "broadcasts").await, 1);
    db.cleanup().await;
}

#[tokio::test]
async fn название_только_в_теме_делит_письма_а_бот_и_сайт_не_повторяются() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let sender = FakeSender::new();
    let mail = FakeMail::new();
    let ctx = context_with(store, Some(sender.clone()), Some(mail.clone()));
    site::switch(&ctx, true, None).await.unwrap();
    let now = now_of(store).await;
    let client = mail_client(store, Some(32_201), Some("subject@example.com")).await;
    pair(store, client, now).await;
    let chat_only = tg_client(store, 32_202).await;
    pair(store, chat_only, now).await;
    let draft = RuleDraft {
        text: "Подписка скоро закончится".into(),
        ..soon(Channel::Both)
    };
    made(&ctx, &draft).await;
    auto::check(&ctx, now).await.unwrap();
    let letters = spawn_mail(&ctx, &mail, fast_mail());
    send(&ctx, store, &sender).await;
    letters.stop().await;
    assert_eq!(mail.mailed().len(), 2);
    for (client, chat) in [(client, 32_201), (chat_only, 32_202)] {
        assert_eq!(texts_to(&sender, chat).len(), 1);
        assert_eq!(texts_for(&ctx, client).await.len(), 1);
    }
    db.cleanup().await;
}

#[tokio::test]
async fn у_каждого_языка_своя_подстановка_и_своё_имя_подписки_без_тарифа() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let sender = FakeSender::new();
    let ctx = context_with(store, Some(sender.clone()), None);
    let now = now_of(store).await;
    let due = now + Span::days(3) - Span::hours(1);
    let ru = tg_client(store, 32_301).await;
    let en = tg_client(store, 32_302).await;
    english(store, en).await;
    let gone = tariff(store, "Удалённый").await;
    for client in [ru, en] {
        pair(store, client, now).await;
        sub(store, client, "paid", Some(gone), due).await;
    }
    set(
        store,
        "UPDATE tariffs SET deleted_at = now() WHERE id = $1",
        gone,
    )
    .await;
    let mut draft = soon(Channel::Bot);
    draft.en = Some(Localized {
        subject: None,
        text: "Your plan: {tariff}".into(),
        buttons: Vec::new(),
    });
    let rule = made(&ctx, &draft).await;
    auto::check(&ctx, now).await.unwrap();
    send(&ctx, store, &sender).await;
    let sorted = |mut texts: Vec<String>| {
        texts.sort();
        texts
    };
    assert_eq!(
        texts_to(&sender, 32_301),
        sorted(
            [FIRST, SECOND, "Подписка"]
                .map(|name| format!("Ваш тариф: <b>{name}</b>"))
                .to_vec()
        )
    );
    assert_eq!(
        texts_to(&sender, 32_302),
        sorted(
            [FIRST, SECOND, "Subscription"]
                .map(|name| format!("Your plan: {name}"))
                .to_vec()
        )
    );

    let only_ru = RuleDraft {
        en: Some(Localized {
            subject: None,
            text: "Your plan ends soon".into(),
            buttons: Vec::new(),
        }),
        ..soon(Channel::Bot)
    };
    auto::switch_rule(&ctx, rule.id, false, None).await.unwrap();
    made(&ctx, &only_ru).await;
    auto::check(&ctx, now).await.unwrap();
    send(&ctx, store, &sender).await;
    assert_eq!(texts_to(&sender, 32_301).len(), 6);
    assert_eq!(texts_to(&sender, 32_302).len(), 4);
    db.cleanup().await;
}

#[tokio::test]
async fn пробная_подписка_называется_так_же_как_в_боте() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let sender = FakeSender::new();
    let now = now_of(store).await;
    let due = now + Span::hours(23);
    let trial_order = serde_json::json!({ "type": "trial" });
    let mut clients = Vec::new();
    for (chat, title) in [(32_401, "🎈 Проба на неделю"), (32_402, "Пробный период")]
    {
        let client = tg_client(store, chat).await;
        let id = sub(store, client, "trial", None, due).await;
        order(
            store,
            client,
            Some(id),
            "trial",
            trial_order.clone(),
            now,
            Some(now),
        )
        .await;
        let mut conn = store.conn().await.unwrap();
        sqlx::query(
            "UPDATE orders SET snapshot = jsonb_build_object('name', $2::text) WHERE client_id = $1",
        )
        .bind(client.0)
        .bind(title)
        .execute(conn.conn())
        .await
        .unwrap();
        clients.push(client);
    }
    let draft = named(Trigger::TrialExpiring, 1, Channel::Bot);
    let each = variants_context(store, sender.clone());
    let rule = made(&each, &draft).await;
    auto::check(&each, now).await.unwrap();
    send(&each, store, &sender).await;
    assert_eq!(
        texts_to(&sender, 32_401),
        vec!["Ваш тариф: <b>🎈 Проба на неделю</b>"]
    );
    assert_eq!(
        texts_to(&sender, 32_402),
        vec!["Ваш тариф: <b>Подписка</b>"]
    );
    auto::switch_rule(&each, rule.id, false, None)
        .await
        .unwrap();

    let single = context_with(store, Some(sender.clone()), None);
    made(&single, &draft).await;
    auto::check(&single, now).await.unwrap();
    send(&single, store, &sender).await;
    assert!(texts_to(&sender, 32_401).contains(&"Ваш тариф: <b>Подписка</b>".to_string()));
    db.cleanup().await;
}

#[tokio::test]
async fn без_единой_подписки_вместо_тарифа_стоит_подписка() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let sender = FakeSender::new();
    let ctx = context_with(store, Some(sender.clone()), None);
    let now = now_of(store).await;
    let never = tg_client(store, 32_501).await;
    super::auto_promo_tests::registered(store, never, "bot", now - Span::days(30) - Span::hours(2))
        .await;
    made(&ctx, &named(Trigger::Lapsed, 30, Channel::Bot)).await;
    auto::check(&ctx, now).await.unwrap();
    send(&ctx, store, &sender).await;
    assert_eq!(
        texts_to(&sender, 32_501),
        vec!["Ваш тариф: <b>Подписка</b>"]
    );
    db.cleanup().await;
}

#[tokio::test]
async fn счёт_на_смену_тарифа_называет_тот_тариф_который_выбрали() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let sender = FakeSender::new();
    let ctx = context_with(store, Some(sender.clone()), None);
    let now = now_of(store).await;
    let client = tg_client(store, 32_601).await;
    let had = tariff(store, FIRST).await;
    let wanted = tariff(store, SECOND).await;
    let id = sub(store, client, "paid", Some(had), now + Span::days(9)).await;
    order(
        store,
        client,
        Some(id),
        "change",
        serde_json::json!({ "type": "subscription", "tariff_id": wanted, "period_id": 1,
            "extra_devices": 0, "target": id }),
        now - Span::days(1) - Span::hours(1),
        None,
    )
    .await;
    made(&ctx, &named(Trigger::UnpaidOrder, 1, Channel::Bot)).await;
    auto::check(&ctx, now).await.unwrap();
    send(&ctx, store, &sender).await;
    assert_eq!(
        texts_to(&sender, 32_601),
        vec![format!("Ваш тариф: <b>{SECOND}</b>")]
    );
    db.cleanup().await;
}

fn with_code(mut draft: RuleDraft) -> RuleDraft {
    draft.text = "{tariff}: {promo}".into();
    draft.promo = Some(RulePromo::default());
    draft
}

#[tokio::test]
async fn один_промокод_приходит_в_сообщениях_про_обе_подписки() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let sender = FakeSender::new();
    let ctx = context_with(store, Some(sender.clone()), None);
    module(store, "promo", true).await;
    site::switch(&ctx, true, None).await.unwrap();
    let now = now_of(store).await;
    let together = tg_client(store, 32_701).await;
    pair(store, together, now).await;
    let apart = tg_client(store, 32_702).await;
    let first = tariff(store, FIRST).await;
    let second = tariff(store, SECOND).await;
    let early = sub(
        store,
        apart,
        "paid",
        Some(first),
        now + Span::days(3) - Span::hours(1),
    )
    .await;
    let rule = made(&ctx, &with_code(soon(Channel::Bot))).await;
    assert_eq!(auto::check(&ctx, now).await.unwrap().cases, 3);
    send(&ctx, store, &sender).await;
    sub(
        store,
        apart,
        "paid",
        Some(second),
        now + Span::days(3) - Span::hours(3),
    )
    .await;
    assert_eq!(auto::check(&ctx, now).await.unwrap().cases, 1);
    assert_eq!(auto::check(&ctx, now).await.unwrap().cases, 0);
    send(&ctx, store, &sender).await;
    auto::check(&ctx, now).await.unwrap();

    for (client, chat) in [(together, 32_701), (apart, 32_702)] {
        let code = code_of(store, client).await.code;
        let mut wanted = vec![
            format!("{FIRST}: <code>{code}</code>"),
            format!("{SECOND}: <code>{code}</code>"),
        ];
        wanted.sort();
        assert_eq!(texts_to(&sender, chat), wanted);
        let mut seen = texts_for(&ctx, client).await;
        seen.sort();
        assert_eq!(seen, wanted);
    }
    assert_eq!(
        states(store).await,
        vec![(together.0, "sent".into()), (apart.0, "sent".into())]
    );
    let view = auto::rule(&ctx, rule.id).await.unwrap();
    assert_eq!((view.promo_count.issued, view.promo_count.used), (2, 0));

    exec_at(
        store,
        "UPDATE subscriptions SET expire_at = $2 WHERE id = $1",
        early,
        now + Span::days(3) - Span::hours(5),
    )
    .await;
    assert_eq!(auto::check(&ctx, now).await.unwrap().cases, 0);
    db.cleanup().await;
}

#[tokio::test]
async fn личная_скидка_на_две_подписки_одна() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let sender = FakeSender::new();
    let ctx = context_with(store, Some(sender.clone()), None);
    let now = now_of(store).await;
    let client = tg_client(store, 32_801).await;
    let (_, _) = pair(store, client, now).await;
    let mut draft = soon(Channel::Bot);
    draft.text = "{tariff}: {discount}".into();
    draft.promo = Some(RulePromo {
        percent: 15,
        personal: Some(Personal { once: true }),
        ..RulePromo::default()
    });
    let rule = made(&ctx, &draft).await;
    assert_eq!(auto::check(&ctx, now).await.unwrap().queued, 2);
    send(&ctx, store, &sender).await;
    let third = tariff(store, "Третий").await;
    sub(
        store,
        client,
        "paid",
        Some(third),
        now + Span::days(3) - Span::hours(4),
    )
    .await;
    assert_eq!(auto::check(&ctx, now).await.unwrap().queued, 1);
    send(&ctx, store, &sender).await;
    let mut wanted = [FIRST, SECOND, "Третий"]
        .map(|name| format!("{name}: 15%"))
        .to_vec();
    wanted.sort();
    assert_eq!(texts_to(&sender, 32_801), wanted);
    assert_eq!(rows(store, "client_discounts").await, 1);
    assert_eq!(rows(store, "auto_broadcast_codes").await, 1);
    let view = auto::rule(&ctx, rule.id).await.unwrap();
    assert_eq!(view.promo_count.issued, 1);
    db.cleanup().await;
}

#[tokio::test]
async fn продление_одной_подписки_не_отменяет_сообщение_о_другой_а_потраченный_код_отменяет() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let sender = FakeSender::new();
    let ctx = context_with(store, Some(sender.clone()), None);
    module(store, "promo", true).await;
    let now = now_of(store).await;
    let renewed = tg_client(store, 32_901).await;
    let (first, _) = pair(store, renewed, now).await;
    let fresh = tg_client(store, 32_902).await;
    pair(store, fresh, now).await;
    made(&ctx, &with_code(soon(Channel::Bot))).await;
    assert_eq!(auto::check(&ctx, now).await.unwrap().queued, 4);
    let paid = now_of(store).await + Span::seconds(1);
    order(
        store,
        renewed,
        Some(first),
        "renewal",
        serde_json::json!({}),
        paid,
        Some(paid),
    )
    .await;
    paid_order(store, fresh, paid).await;
    send(&ctx, store, &sender).await;
    let code = code_of(store, renewed).await;
    assert_eq!(
        texts_to(&sender, 32_901),
        vec![format!("{SECOND}: <code>{}</code>", code.code)]
    );
    assert!(texts_to(&sender, 32_902).is_empty());
    auto::check(&ctx, now).await.unwrap();
    assert_eq!(
        states(store).await,
        vec![(renewed.0, "sent".into()), (fresh.0, "dropped".into())]
    );

    exec(
        store,
        "UPDATE promo_codes SET active = false WHERE id = $1",
        code.id,
    )
    .await;
    let third = tariff(store, "Третий").await;
    sub(
        store,
        renewed,
        "paid",
        Some(third),
        now + Span::days(3) - Span::hours(4),
    )
    .await;
    assert_eq!(auto::check(&ctx, now).await.unwrap().cases, 0);
    db.cleanup().await;
}

#[tokio::test]
async fn выключенный_модуль_промокодов_держит_и_сообщение_с_общим_кодом() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let sender = FakeSender::new();
    let ctx = context_with(store, Some(sender.clone()), None);
    module(store, "promo", true).await;
    let now = now_of(store).await;
    let client = tg_client(store, 33_001).await;
    pair(store, client, now).await;
    let rule = made(&ctx, &with_code(soon(Channel::Bot))).await;
    auto::check(&ctx, now).await.unwrap();
    module(store, "promo", false).await;
    let engine = super::tests::spawn_engine(&ctx, &sender, super::tests::fast());
    tokio::time::sleep(Duration::from_millis(400)).await;
    engine.stop().await;
    assert!(sender.sent().is_empty());
    assert!(queue(store).await.iter().all(|row| row.2 == "pending"));
    auto::switch_rule(&ctx, rule.id, false, None).await.unwrap();
    assert!(queue(store).await.iter().all(|row| row.2 == "skipped"));
    assert_eq!(states(store).await, vec![(client.0, "dropped".into())]);
    db.cleanup().await;
}

#[tokio::test]
async fn минутное_правило_не_пишет_о_продлённой_но_пишет_о_другой() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let sender = FakeSender::new();
    let ctx = context_with(store, Some(sender.clone()), None);
    let now = now_of(store).await;
    let client = tg_client(store, 33_101).await;
    let first = tariff(store, FIRST).await;
    let second = tariff(store, SECOND).await;
    let renewed = sub(store, client, "paid", Some(first), now + Span::minutes(25)).await;
    sub(store, client, "paid", Some(second), now + Span::minutes(20)).await;
    let draft = RuleDraft {
        amount: 30,
        unit: Unit::Minutes,
        ..soon(Channel::Bot)
    };
    made(&ctx, &draft).await;
    assert_eq!(auto::check(&ctx, now).await.unwrap().queued, 2);
    exec_at(
        store,
        "UPDATE subscriptions SET expire_at = $2 WHERE id = $1",
        renewed,
        now + Span::days(30),
    )
    .await;
    send(&ctx, store, &sender).await;
    assert_eq!(
        texts_to(&sender, 33_101),
        vec![format!("Ваш тариф: <b>{SECOND}</b>")]
    );
    let reasons: Vec<Option<String>> = queue(store).await.into_iter().map(|row| row.3).collect();
    assert!(reasons.contains(&Some(super::store::RENEWED.to_string())));
    db.cleanup().await;
}

#[tokio::test]
async fn название_берётся_на_момент_события_и_переживает_удаление_подписки() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let sender = FakeSender::new();
    let ctx = context_with(store, Some(sender.clone()), None);
    site::switch(&ctx, true, None).await.unwrap();
    let now = now_of(store).await;
    let client = tg_client(store, 33_201).await;
    let (first, _) = pair(store, client, now).await;
    made(&ctx, &soon(Channel::Bot)).await;
    auto::check(&ctx, now).await.unwrap();
    exec(store, "DELETE FROM subscriptions WHERE id = $1", first).await;
    let mut conn = store.conn().await.unwrap();
    sqlx::query("UPDATE tariffs SET name = repeat('ы', 100)")
        .execute(conn.conn())
        .await
        .unwrap();
    drop(conn);
    send(&ctx, store, &sender).await;
    assert_eq!(texts_to(&sender, 33_201), both());
    let mut seen = texts_for(&ctx, client).await;
    seen.sort();
    assert_eq!(seen, both());
    db.cleanup().await;
}

#[tokio::test]
async fn отписка_и_остановка_бота_действуют_на_обе_подписки() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let sender = FakeSender::new();
    let mail = FakeMail::new();
    let ctx = context_with(store, Some(sender.clone()), Some(mail.clone()));
    let now = now_of(store).await;
    let client = mail_client(store, Some(33_301), Some("off@example.com")).await;
    pair(store, client, now).await;
    let mut conn = store.conn().await.unwrap();
    sqlx::query(
        "INSERT INTO broadcast_unsubscribes (email, client_id) VALUES ('off@example.com', $1)",
    )
    .bind(client.0)
    .execute(conn.conn())
    .await
    .unwrap();
    drop(conn);
    exec(
        store,
        "UPDATE clients SET bot_unreachable = true WHERE id = $1",
        client.0,
    )
    .await;
    let rule = made(&ctx, &soon(Channel::Both)).await;
    let report = auto::check(&ctx, now).await.unwrap();
    assert_eq!((report.cases, report.queued), (2, 0));
    assert!(queue(store).await.is_empty());
    assert_eq!(
        auto::rule(&ctx, rule.id).await.unwrap().stats.unreachable,
        2
    );
    db.cleanup().await;
}

#[tokio::test]
async fn тем_у_кого_уже_случилось_приходит_одно_сообщение_о_последней_подписке() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let sender = FakeSender::new();
    let ctx = context_with(store, Some(sender.clone()), None);
    let now = now_of(store).await;
    let client = tg_client(store, 33_401).await;
    let first = tariff(store, FIRST).await;
    let second = tariff(store, SECOND).await;
    sub(store, client, "paid", Some(first), now - Span::days(40)).await;
    sub(store, client, "paid", Some(second), now - Span::days(20)).await;
    let rule = made(&ctx, &named(Trigger::Expired, 1, Channel::Bot)).await;
    auto::start_catch_up(&ctx, rule.id, 1, None).await.unwrap();
    auto::check(&ctx, now).await.unwrap();
    auto::check(&ctx, now).await.unwrap();
    send(&ctx, store, &sender).await;
    assert_eq!(
        texts_to(&sender, 33_401),
        vec![format!("Ваш тариф: <b>{SECOND}</b>")]
    );
    db.cleanup().await;
}

#[tokio::test]
async fn карточка_о_второй_подписке_остаётся_после_продления_первой() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let sender = FakeSender::new();
    let ctx = context_with(store, Some(sender.clone()), None);
    site::switch(&ctx, true, None).await.unwrap();
    let now = now_of(store).await;
    let client = tg_client(store, 33_501).await;
    let (first, second) = pair(store, client, now).await;
    let draft = RuleDraft {
        site: Some(RuleShow {
            shown: true,
            card: true,
            days: 3,
        }),
        ..soon(Channel::Bot)
    };
    made(&ctx, &draft).await;
    auto::check(&ctx, now).await.unwrap();
    send(&ctx, store, &sender).await;
    assert!(news(&ctx, client).await.card.is_some());
    for (id, name) in [(first, Some(SECOND)), (second, None)] {
        let paid = now_of(store).await + Span::seconds(1);
        order(
            store,
            client,
            Some(id),
            "renewal",
            serde_json::json!({}),
            paid,
            Some(paid),
        )
        .await;
        assert_eq!(
            news(&ctx, client).await.card.map(|card| card.text),
            name.map(|name| format!("Ваш тариф: <b>{name}</b>"))
        );
    }
    db.cleanup().await;
}

#[tokio::test]
async fn у_события_без_подписки_подстановку_не_сохранить() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let ctx = context_with(store, Some(FakeSender::new()), Some(FakeMail::new()));
    for trigger in [Trigger::NoPurchase, Trigger::NoSubscription] {
        let err = create_rule(&ctx, &named(trigger, 1, Channel::Bot), None)
            .await
            .unwrap_err();
        let text = err.to_string();
        assert!(
            text.contains(trigger.title()) && text.contains("Уберите {tariff}"),
            "{text}"
        );
        assert_eq!(code(err), "broadcast.invalid");
        let mut by_subject = named(trigger, 1, Channel::Email);
        by_subject.text = "Привет".into();
        assert!(create_rule(&ctx, &by_subject, None).await.is_err());
        let mut by_english = named(trigger, 1, Channel::Bot);
        by_english.text = "Привет".into();
        by_english.en = Some(Localized {
            subject: None,
            text: "Plan {tariff}".into(),
            buttons: Vec::new(),
        });
        assert!(create_rule(&ctx, &by_english, None).await.is_err());
    }
    let rule = made(&ctx, &named(Trigger::Expired, 1, Channel::Bot)).await;
    let moved = auto::update_rule(
        &ctx,
        rule.id,
        &named(Trigger::NoPurchase, 1, Channel::Bot),
        None,
    )
    .await;
    assert!(moved.is_err());
    assert_eq!(
        auto::rule(&ctx, rule.id).await.unwrap().trigger,
        Trigger::Expired
    );
    db.cleanup().await;
}

#[tokio::test]
async fn длина_проверяется_с_самым_длинным_названием() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let sender = FakeSender::new();
    let ctx = context_with(store, Some(sender.clone()), None);
    let long = "я".repeat(90);
    let id = tariff(store, &long).await;
    let picture = upload_image(&ctx, &png(600, 400), None).await.unwrap().id;
    let with_picture = |length: usize| RuleDraft {
        text: format!("{}{{tariff}}", "о".repeat(length)),
        image_id: Some(picture),
        ..soon(Channel::Bot)
    };
    let err = create_rule(&ctx, &with_picture(935), None)
        .await
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("Вместе с названием тарифа") && err.contains("1025"),
        "{err}"
    );
    made(&ctx, &with_picture(934)).await;
    let plain = RuleDraft {
        text: format!("{}{{tariff}}", "о".repeat(4_007)),
        ..soon(Channel::Bot)
    };
    assert!(create_rule(&ctx, &plain, None).await.is_err());

    let now = now_of(store).await;
    let client = tg_client(store, 33_601).await;
    sub(
        store,
        client,
        "paid",
        Some(id),
        now + Span::days(3) - Span::hours(1),
    )
    .await;
    set(
        store,
        "UPDATE tariffs SET name = repeat('ж', 100) WHERE id = $1",
        id,
    )
    .await;
    auto::check(&ctx, now).await.unwrap();
    send(&ctx, store, &sender).await;
    let sent = texts_to(&sender, 33_601);
    assert_eq!(sent.len(), 1);
    assert_eq!(visible_len(&sent[0]), CAPTION_MAX);
    assert!(sent[0].ends_with("жж…"));
    db.cleanup().await;
}

#[tokio::test]
async fn проверка_и_вид_письма_показывают_пример_названия() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    owner(&db).await;
    let sender = FakeSender::new();
    let ctx = context_with(store, Some(sender.clone()), Some(FakeMail::new()));
    let client = tg_client(store, 33_701).await;
    module(store, "broadcast", true).await;
    let registry = Arc::new(ModuleRegistry::new(crate::catalog::all()).unwrap());
    let app = registry.admin_router(ctx);
    let call = |path: &str, body: serde_json::Value| {
        let app = app.clone();
        let mut request = Request::post(format!("/broadcast/{path}"))
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        request.extensions_mut().insert(admin(AdminRole::Owner));
        async move { app.oneshot(request).await.unwrap() }
    };
    let response = call(
        "test",
        serde_json::json!({ "client_id": client, "text": "Тариф <b>{tariff}</b>", "tariff": true }),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    call(
        "test",
        serde_json::json!({ "client_id": client, "text": "Разовая {tariff}" }),
    )
    .await;
    let mut sent = texts_to(&sender, 33_701);
    sent.sort();
    assert_eq!(sent, vec!["Разовая {tariff}", "Тариф <b>🚀 Стандарт</b>"]);
    let letter = json_of(
        call(
            "letter",
            serde_json::json!({ "subject": "About {tariff}", "text": "Plan {tariff}", "tariff": true,
                "locale": "en" }),
        )
        .await,
    )
    .await;
    assert_eq!(letter["subject"], "About 🚀 Standard");
    assert!(letter["html"].as_str().unwrap().contains("🚀 Standard"));
    db.cleanup().await;
}

#[tokio::test]
async fn правило_сохранённое_с_подстановкой_до_обновления_не_ломает_старую_пачку() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let sender = FakeSender::new();
    let ctx = context_with(store, Some(sender.clone()), None);
    let now = now_of(store).await;
    let client = tg_client(store, 33_801).await;
    let (first, _) = pair(store, client, now).await;
    set(store, "DELETE FROM subscriptions WHERE id = $1", first).await;
    made(&ctx, &soon(Channel::Bot)).await;
    auto::check(&ctx, now).await.unwrap();
    set(
        store,
        "DELETE FROM auto_broadcast_tariffs WHERE client_id = $1",
        client.0,
    )
    .await;
    send(&ctx, store, &sender).await;
    assert_eq!(
        texts_to(&sender, 33_801),
        vec!["Ваш тариф: <b>{tariff}</b>"]
    );
    db.cleanup().await;
}

#[test]
fn название_экранируется_в_разметке_и_кодируется_в_ссылке() {
    assert_eq!(
        html("<b>{tariff}</b> и {tariff}", "A<b> & \"C\" 🌿"),
        "<b>A&lt;b&gt; &amp; &quot;C&quot; 🌿</b> и A&lt;b&gt; &amp; &quot;C&quot; 🌿"
    );
    assert_eq!(
        html(
            "<a href=\"https://example.com/?t={tariff}\">{tariff}</a>",
            "А 1"
        ),
        "<a href=\"https://example.com/?t=%D0%90%201\">А 1</a>"
    );
    assert_eq!(plain("О {tariff}", "A & <B>"), "О A & <B>");
    assert_eq!(html("{tariff", "А"), "{tariff");
    assert_eq!(html("{TARIFF} {имя}", "А"), "{TARIFF} {имя}");
    assert_eq!(html("{tariff}", "{promo}"), "{promo}");
    assert_eq!(sample("a < b {tariff}", "X"), "a &lt; b X");
    assert_eq!(sample("просто", "X"), "просто");
    assert_ne!(example(Locale::Ru), example(Locale::En));
}

#[test]
fn слишком_длинное_название_укорачивается_а_не_роняет_сообщение() {
    let text = format!("{}{{tariff}} {{tariff}}", "а".repeat(1_000));
    let shown = fitted(&text, &"🚀".repeat(50), true);
    assert!(
        visible_len(&shown) <= CAPTION_MAX,
        "{}",
        visible_len(&shown)
    );
    assert_eq!(shown.matches('…').count(), 2);
    assert!(shown.contains("🚀…"));
    assert_eq!(fitted(&text, "Ок", true), html(&text, "Ок"));
    let roomy = fitted(&text, &"🚀".repeat(50), false);
    assert_eq!(roomy, html(&text, &"🚀".repeat(50)));
}

#[test]
fn одна_подписка_занимает_одно_место_а_новая_следующее() {
    let mut parts = Parts::default();
    let place =
        |parts: &mut Parts, client, id| parts.place(client, Locale::Ru, About::of(Some(id), "Имя"));
    assert_eq!(place(&mut parts, 1, 10), 0);
    assert_eq!(place(&mut parts, 1, 11), 1);
    assert_eq!(place(&mut parts, 1, 10), 0);
    assert_eq!(place(&mut parts, 2, 11), 0);
    assert_eq!(parts.place(1, Locale::En, About::of(Some(11), "Имя")), 0);
    assert_eq!(parts.place(1, Locale::Ru, About::of(None, "Имя")), 2);
    assert_eq!(parts.place(1, Locale::Ru, About::of(None, "Имя")), 2);
}
