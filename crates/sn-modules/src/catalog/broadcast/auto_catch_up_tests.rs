use super::auto::{self, ReachQuery, RuleDraft, Trigger};
use super::auto_catch_up::{CatchUpState, portion};
use super::auto_promo::{PromoCount, RulePromo};
use super::auto_promo_tests::{
    code_of, exec, exec_at, fired, ids, lapse, module, now_of, paid_order, plain_draft, queue,
    quiet, registered, rule_draft, send, sub,
};
use super::tests::{
    FakeMail, FakeSender, admin, code, context_with, json_of, mail_client, owner, tg_client,
};
use super::*;
use crate::registry::ModuleRegistry;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use sn_domain::access::AdminRole;
use sn_store::Store;
use sn_store::testing::test_store;
use tower::ServiceExt;

fn query(draft: &RuleDraft, id: Option<i64>) -> EarlierQuery {
    EarlierQuery {
        rule: ReachQuery {
            trigger: draft.trigger,
            amount: draft.amount,
            unit: draft.unit,
            percent: draft.percent,
            with_autorenew: draft.with_autorenew,
            id,
            audience: draft.audience.clone(),
            promo: draft.promo,
        },
        channel: draft.channel,
    }
}

async fn earlier(ctx: &ModuleContext, draft: &RuleDraft, id: Option<i64>) -> i64 {
    rule_earlier(ctx, &query(draft, id)).await.unwrap().clients
}

async fn state(ctx: &ModuleContext, id: i64) -> Option<(CatchUpState, i64, i64)> {
    rule(ctx, id)
        .await
        .unwrap()
        .catch_up
        .map(|c| (c.state, c.queued, c.total))
}

async fn crowd(store: &Store, from: i64, count: i64, expire_at: DateTime<Utc>) {
    let mut conn = store.conn().await.unwrap();
    sqlx::query(
        "WITH c AS (INSERT INTO clients (registration_source) \
             SELECT 'bot' FROM generate_series(1, $2) RETURNING id), \
         n AS (SELECT id, row_number() OVER (ORDER BY id) AS at FROM c), \
         i AS (INSERT INTO client_identities (client_id, kind, value, verified) \
             SELECT id, 'telegram', ($1 + at)::text, true FROM n) \
         INSERT INTO subscriptions (client_id, kind, expire_at) SELECT id, 'paid', $3 FROM n",
    )
    .bind(from)
    .bind(count)
    .bind(expire_at)
    .execute(conn.conn())
    .await
    .unwrap();
}

#[tokio::test]
async fn давно_ушедшим_пишет_только_после_подтверждения_и_один_раз() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let sender = FakeSender::new();
    let ctx = context_with(store, Some(sender.clone()), None);
    let now = now_of(store).await;
    let old = now - Span::days(400);

    let gone = tg_client(store, 7601).await;
    lapse(store, gone, 45, now).await;
    let long_gone = tg_client(store, 7602).await;
    lapse(store, long_gone, 200, now).await;
    let never = tg_client(store, 7603).await;
    registered(store, never, "bot", now - Span::days(90)).await;
    let bought_before = tg_client(store, 7604).await;
    registered(store, bought_before, "migration", old).await;
    lapse(store, bought_before, 120, now).await;

    let fresh = tg_client(store, 7605).await;
    lapse(store, fresh, 30, now).await;
    let moved = tg_client(store, 7606).await;
    registered(store, moved, "import", old).await;
    let moved_trial = tg_client(store, 7607).await;
    registered(store, moved_trial, "migration", old).await;
    sub(store, moved_trial, "trial", now - Span::days(120)).await;
    let renewed = tg_client(store, 7608).await;
    lapse(store, renewed, 60, now).await;
    sub(store, renewed, "paid", now + Span::days(3)).await;
    let early = tg_client(store, 7609).await;
    lapse(store, early, 10, now).await;
    let blocked = tg_client(store, 7610).await;
    lapse(store, blocked, 60, now).await;
    exec(
        store,
        "UPDATE clients SET bot_unreachable = true WHERE id = $1",
        blocked.0,
    )
    .await;
    let mail_only = mail_client(store, None, Some("mail@example.com")).await;
    lapse(store, mail_only, 60, now).await;

    let draft = rule_draft(Trigger::Lapsed, 30, Channel::Bot);
    let mailed = RuleDraft {
        channel: Channel::Both,
        ..draft.clone()
    };
    assert_eq!(earlier(&ctx, &draft, None).await, 4);
    assert_eq!(earlier(&ctx, &mailed, None).await, 5);
    let rule = create_rule(&ctx, &draft, None).await.unwrap();
    assert_eq!(rule.catch_up, None);
    assert_eq!(
        rule_earlier(&ctx, &query(&draft, Some(rule.id)))
            .await
            .unwrap(),
        EarlierReach {
            clients: 4,
            minutes: 5
        }
    );
    auto::check(&ctx, now).await.unwrap();
    auto::check(&ctx, now_of(store).await).await.unwrap();
    assert_eq!(fired(store, rule.id).await, vec![fresh.0]);

    let started = start_catch_up(&ctx, rule.id, 4, None).await.unwrap();
    let run = started.catch_up.unwrap();
    assert_eq!(
        (run.state, run.queued, run.total, run.minutes_left),
        (CatchUpState::Running, 0, 4, 5)
    );
    let late = tg_client(store, 7611).await;
    registered(store, late, "import", old).await;
    lapse(store, late, 300, now).await;

    let report = auto::check(&ctx, now_of(store).await).await.unwrap();
    assert_eq!((report.cases, report.queued), (4, 4));
    let expected = [gone, long_gone, never, bought_before, fresh];
    assert_eq!(fired(store, rule.id).await, ids(&expected));
    assert_eq!(state(&ctx, rule.id).await, Some((CatchUpState::Done, 4, 4)));
    send(&ctx, store, &sender).await;
    let mut chats = sender.chats();
    chats.sort_unstable();
    assert_eq!(chats, vec![7601, 7602, 7603, 7604, 7605]);
    for client in expected {
        assert!(code_of(store, client).await.code.starts_with("SALE-"));
    }
    let again = auto::check(&ctx, now_of(store).await).await.unwrap();
    assert_eq!((again.cases, again.queued), (0, 0));
    assert_eq!(earlier(&ctx, &draft, Some(rule.id)).await, 1);
    assert_eq!(sender.sent().len(), 5);
    db.cleanup().await;
}

#[tokio::test]
async fn отправка_идёт_порциями_начиная_с_недавних_и_ждёт_очередь() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let ctx = context_with(store, Some(FakeSender::new()), None);
    let now = now_of(store).await;
    let size = portion(Channel::Bot);
    crowd(store, 700_000, size, now - Span::days(40)).await;
    crowd(store, 800_000, 30, now - Span::days(400)).await;
    let draft = plain_draft(Trigger::Expired, 7);
    let rule = create_rule(&ctx, &draft, None).await.unwrap();
    let total = size + 30;
    let seen = rule_earlier(&ctx, &query(&draft, Some(rule.id)))
        .await
        .unwrap();
    assert_eq!((seen.clients, seen.minutes), (total, 10));
    let started = start_catch_up(&ctx, rule.id, total, None).await.unwrap();
    assert_eq!(started.catch_up.unwrap().minutes_left, 10);

    let first = auto::check(&ctx, now_of(store).await).await.unwrap();
    assert_eq!(first.queued as i64, size);
    let chats: Vec<i64> = {
        let mut conn = store.conn().await.unwrap();
        sqlx::query_scalar("SELECT chat_id FROM broadcast_recipients")
            .fetch_all(conn.conn())
            .await
            .unwrap()
    };
    assert!(chats.iter().all(|chat| *chat < 800_000), "{chats:?}");
    assert_eq!(
        state(&ctx, rule.id).await,
        Some((CatchUpState::Running, size, total))
    );
    let busy = auto::check(&ctx, now_of(store).await).await.unwrap();
    assert_eq!(busy.queued, 0);

    exec(
        store,
        "UPDATE broadcast_recipients SET state = 'sent', done_at = now() \
         WHERE client_id IN (SELECT client_id FROM broadcast_recipients WHERE $1 > 0 ORDER BY client_id LIMIT 10)",
        1,
    )
    .await;
    let partly = auto::check(&ctx, now_of(store).await).await.unwrap();
    assert_eq!(partly.queued, 10);
    assert_eq!(
        state(&ctx, rule.id).await,
        Some((CatchUpState::Running, size + 10, total))
    );
    exec(
        store,
        "UPDATE broadcast_recipients SET state = 'sent', done_at = now() WHERE $1 > 0",
        1,
    )
    .await;
    let last = auto::check(&ctx, now_of(store).await).await.unwrap();
    assert_eq!(last.queued, 20);
    let finished = auto::rule(&ctx, rule.id).await.unwrap();
    let run = finished.catch_up.unwrap();
    assert_eq!(
        (run.state, run.queued, run.total, run.minutes_left),
        (CatchUpState::Done, total, total, 0)
    );
    assert!(run.finished_at.is_some());
    db.cleanup().await;
}

#[tokio::test]
async fn одному_человеку_уходит_одно_сообщение_о_прошлом() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let sender = FakeSender::new();
    let ctx = context_with(store, Some(sender.clone()), None);
    let now = now_of(store).await;
    let many = tg_client(store, 7701).await;
    for days in [20, 90, 400] {
        lapse(store, many, days, now).await;
    }
    let both = tg_client(store, 7702).await;
    lapse(store, both, 3, now).await;
    lapse(store, both, 90, now).await;
    let draft = plain_draft(Trigger::Expired, 3);
    let rule = create_rule(&ctx, &draft, None).await.unwrap();
    assert_eq!(earlier(&ctx, &draft, Some(rule.id)).await, 2);
    start_catch_up(&ctx, rule.id, 2, None).await.unwrap();
    auto::check(&ctx, now_of(store).await).await.unwrap();
    assert_eq!(state(&ctx, rule.id).await, Some((CatchUpState::Done, 1, 2)));
    send(&ctx, store, &sender).await;
    assert_eq!(sender.chats(), vec![7701, 7702]);
    assert_eq!(earlier(&ctx, &draft, Some(rule.id)).await, 0);

    let tomorrow = now_of(store).await + Span::days(1);
    auto::check(&ctx, tomorrow).await.unwrap();
    assert_eq!(sender.sent().len(), 2);
    assert_eq!(queue(store).await.len(), 2);
    db.cleanup().await;
}

#[tokio::test]
async fn отправка_останавливается_вместе_с_правилом_и_при_смене_условий() {
    let Some(db) = test_store().await else {
        return;
    };
    owner(&db).await;
    let store = &db.store;
    let ctx = context_with(store, Some(FakeSender::new()), None);
    let now = now_of(store).await;
    let gone = tg_client(store, 7801).await;
    lapse(store, gone, 100, now).await;
    let draft = plain_draft(Trigger::Lapsed, 30);
    let rule = create_rule(&ctx, &draft, None).await.unwrap();
    let begin = async || start_catch_up(&ctx, rule.id, 1, None).await.unwrap();
    let running = Some((CatchUpState::Running, 0, 1));
    let stopped = Some((CatchUpState::Stopped, 0, 1));

    begin().await;
    assert_eq!(state(&ctx, rule.id).await, running);
    stop_catch_up(&ctx, rule.id, Some(sn_domain::ids::AdminId(1)))
        .await
        .unwrap();
    assert_eq!(state(&ctx, rule.id).await, stopped);
    stop_catch_up(&ctx, rule.id, None).await.unwrap();

    begin().await;
    let text = RuleDraft {
        text: "Другой текст".into(),
        ..draft.clone()
    };
    update_rule(&ctx, rule.id, &text, None).await.unwrap();
    assert_eq!(state(&ctx, rule.id).await, running);
    let hours = RuleDraft {
        amount: 120,
        unit: auto::Unit::Hours,
        ..text.clone()
    };
    for changed in [
        hours.clone(),
        RuleDraft {
            trigger: Trigger::Expired,
            ..text.clone()
        },
        RuleDraft {
            channel: Channel::Both,
            subject: Some("Тема".into()),
            ..text.clone()
        },
        RuleDraft {
            audience: Some(
                serde_json::from_value(serde_json::json!({ "source": ["web"] })).unwrap(),
            ),
            ..text.clone()
        },
        RuleDraft {
            promo: Some(RulePromo::default()),
            ..text.clone()
        },
        RuleDraft {
            enabled: false,
            ..text.clone()
        },
    ] {
        if changed.channel.has(Lane::Email) {
            let mail = FakeMail::new();
            let ctx = context_with(store, Some(FakeSender::new()), Some(mail));
            update_rule(&ctx, rule.id, &changed, None).await.unwrap();
        } else {
            update_rule(&ctx, rule.id, &changed, None).await.unwrap();
        }
        assert_eq!(state(&ctx, rule.id).await, stopped, "{changed:?}");
        update_rule(&ctx, rule.id, &text, None).await.unwrap();
        assert_eq!(state(&ctx, rule.id).await, stopped);
        begin().await;
        assert_eq!(state(&ctx, rule.id).await, running);
    }
    switch_rule(&ctx, rule.id, false, None).await.unwrap();
    assert_eq!(state(&ctx, rule.id).await, stopped);
    switch_rule(&ctx, rule.id, true, None).await.unwrap();
    assert_eq!(state(&ctx, rule.id).await, stopped);
    let report = auto::check(&ctx, now_of(store).await).await.unwrap();
    assert_eq!(report.queued, 0);

    begin().await;
    delete_rule(&ctx, rule.id, None).await.unwrap();
    let report = auto::check(&ctx, now_of(store).await).await.unwrap();
    assert_eq!(report.queued, 0);
    let mut conn = store.conn().await.unwrap();
    let (left, starts, stops): (i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM auto_broadcast_catch_ups WHERE state = 'running'), \
         (SELECT count(*) FROM audit_log WHERE action = 'broadcast.auto_catch_up_started'), \
         (SELECT count(*) FROM audit_log WHERE action = 'broadcast.auto_catch_up_stopped')",
    )
    .fetch_one(conn.conn())
    .await
    .unwrap();
    assert_eq!((left, starts, stops), (0, 9, 9));
    drop(conn);
    db.cleanup().await;
}

#[tokio::test]
async fn отправка_не_начинается_без_условий_и_со_старым_числом() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let ctx = context_with(store, Some(FakeSender::new()), None);
    let now = now_of(store).await;
    let draft = rule_draft(Trigger::Lapsed, 30, Channel::Bot);
    let rule = create_rule(
        &ctx,
        &RuleDraft {
            enabled: false,
            ..draft.clone()
        },
        None,
    )
    .await
    .unwrap();
    let refused = async |id: i64, expected: i64| {
        let err = start_catch_up(&ctx, id, expected, None).await.unwrap_err();
        let said = err.to_string();
        (code(err), said)
    };
    let (kind, said) = refused(rule.id, 1).await;
    assert_eq!(kind, "broadcast.catch_up");
    assert!(said.contains("выключено"), "{said}");
    switch_rule(&ctx, rule.id, true, None).await.unwrap();
    let (_, said) = refused(rule.id, 1).await;
    assert!(said.contains("уже нет"), "{said}");

    crowd(store, 910_000, 121, now - Span::days(90)).await;
    let (kind, said) = refused(rule.id, 20).await;
    assert_eq!(kind, "broadcast.catch_up_grew");
    assert!(said.contains("121"), "{said}");
    module(store, "promo", false).await;
    let (kind, _) = refused(rule.id, 121).await;
    assert_eq!(kind, "broadcast.promo");
    module(store, "promo", true).await;

    assert!(start_catch_up(&ctx, rule.id, 21, None).await.is_ok());
    let (_, said) = refused(rule.id, 121).await;
    assert!(said.contains("уже идёт"), "{said}");
    module(store, "promo", false).await;
    assert_eq!(
        auto::check(&ctx, now_of(store).await).await.unwrap().queued,
        0
    );
    module(store, "promo", true).await;
    assert_eq!(
        auto::check(&ctx, now_of(store).await).await.unwrap().queued,
        121
    );

    let soon = create_rule(&ctx, &plain_draft(Trigger::Expiring, 3), None)
        .await
        .unwrap();
    let (kind, _) = refused(soon.id, 1).await;
    assert_eq!(kind, "broadcast.catch_up");
    assert_eq!(
        rule_earlier(
            &ctx,
            &query(&plain_draft(Trigger::Expiring, 3), Some(soon.id))
        )
        .await
        .unwrap(),
        EarlierReach::default()
    );
    let mails = context_with(store, Some(FakeSender::new()), Some(FakeMail::new()));
    let letters = create_rule(
        &mails,
        &RuleDraft {
            channel: Channel::Email,
            subject: Some("Тема".into()),
            ..plain_draft(Trigger::Expired, 3)
        },
        None,
    )
    .await
    .unwrap();
    let (kind, _) = refused(letters.id, 1).await;
    assert_eq!(kind, "broadcast.mail");
    db.cleanup().await;
}

#[tokio::test]
async fn без_почты_отправка_в_оба_канала_ждёт() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let mail = FakeMail::new();
    let ctx = context_with(store, Some(FakeSender::new()), Some(mail.clone()));
    let now = now_of(store).await;
    let chat = tg_client(store, 7901).await;
    let letter = mail_client(store, None, Some("later@example.com")).await;
    for client in [chat, letter] {
        lapse(store, client, 60, now).await;
    }
    let draft = RuleDraft {
        channel: Channel::Both,
        subject: Some("Возвращайтесь".into()),
        ..plain_draft(Trigger::Lapsed, 30)
    };
    let rule = create_rule(&ctx, &draft, None).await.unwrap();
    start_catch_up(&ctx, rule.id, 2, None).await.unwrap();
    *mail.ready.lock().unwrap() = Err("адрес панели не задан".into());
    assert_eq!(
        auto::check(&ctx, now_of(store).await).await.unwrap().queued,
        0
    );
    assert_eq!(
        state(&ctx, rule.id).await,
        Some((CatchUpState::Running, 0, 2))
    );
    let fixed = FakeMail::new();
    let ctx = context_with(store, Some(FakeSender::new()), Some(fixed));
    assert_eq!(
        auto::check(&ctx, now_of(store).await).await.unwrap().queued,
        2
    );
    assert_eq!(state(&ctx, rule.id).await, Some((CatchUpState::Done, 2, 2)));
    let lanes: Vec<(i64, String)> = queue(store)
        .await
        .into_iter()
        .map(|(client, lane, _, _)| (client, lane))
        .collect();
    assert_eq!(
        lanes,
        vec![(chat.0, "bot".into()), (letter.0, "email".into())]
    );
    db.cleanup().await;
}

#[tokio::test]
async fn под_отправку_подходят_и_другие_прошедшие_события() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let ctx = context_with(store, Some(FakeSender::new()), None);
    let now = now_of(store).await;
    let idle = tg_client(store, 8001).await;
    quiet(store, idle, 60, now).await;
    let ended = tg_client(store, 8002).await;
    quiet(store, ended, 60, now).await;
    exec_at(
        store,
        "UPDATE subscriptions SET expire_at = $2 WHERE client_id = $1",
        ended.0,
        now - Span::hours(5),
    )
    .await;
    let trial = tg_client(store, 8003).await;
    sub(store, trial, "trial", now - Span::days(50)).await;
    let fresh = tg_client(store, 8004).await;
    registered(store, fresh, "web", now - Span::days(50)).await;
    let moved = tg_client(store, 8005).await;
    sub(store, moved, "trial", now - Span::days(50)).await;
    let moved_manual = tg_client(store, 8006).await;
    sub(store, moved_manual, "manual", now - Span::days(50)).await;
    let moved_idle = tg_client(store, 8007).await;
    quiet(store, moved_idle, 60, now).await;
    exec(
        store,
        "UPDATE subscriptions SET kind = 'trial' WHERE client_id = $1",
        moved_idle.0,
    )
    .await;
    let moved_buyer = tg_client(store, 8008).await;
    sub(store, moved_buyer, "manual", now - Span::days(50)).await;
    paid_order(store, moved_buyer, now - Span::days(70)).await;
    for client in [moved, moved_manual, moved_idle, moved_buyer] {
        registered(store, client, "migration", now - Span::days(300)).await;
    }
    for (trigger, days, clients) in [
        (Trigger::Idle, 14, 1),
        (Trigger::TrialEnded, 3, 1),
        (Trigger::Expired, 1, 1),
        (Trigger::NoPurchase, 3, 1),
        (Trigger::NoSubscription, 3, 1),
        (Trigger::Lapsed, 30, 3),
        (Trigger::Expiring, 3, 0),
        (Trigger::FirstPurchase, 3, 0),
    ] {
        assert_eq!(
            earlier(&ctx, &plain_draft(trigger, days), None).await,
            clients,
            "{trigger:?}"
        );
    }
    let options = auto::options(&mut store.conn().await.unwrap())
        .await
        .unwrap();
    let past: Vec<Trigger> = options
        .triggers
        .iter()
        .filter(|option| option.catch_up)
        .map(|option| option.key)
        .collect();
    assert_eq!(
        past,
        vec![
            Trigger::NoSubscription,
            Trigger::TrialNotConnected,
            Trigger::TrialEnded,
            Trigger::Expired,
            Trigger::NoPurchase,
            Trigger::Lapsed,
            Trigger::NotConnected,
            Trigger::Idle,
        ]
    );
    db.cleanup().await;
}

#[tokio::test]
async fn в_правиле_видно_сколько_промокодов_выдано_и_использовано() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let sender = FakeSender::new();
    let ctx = context_with(store, Some(sender.clone()), None);
    let now = now_of(store).await;
    let clients = [
        tg_client(store, 8101).await,
        tg_client(store, 8102).await,
        tg_client(store, 8103).await,
    ];
    for client in clients {
        lapse(store, client, 30, now).await;
    }
    let rule = create_rule(&ctx, &rule_draft(Trigger::Lapsed, 30, Channel::Bot), None)
        .await
        .unwrap();
    let other = create_rule(&ctx, &plain_draft(Trigger::Idle, 14), None)
        .await
        .unwrap();
    assert_eq!(rule.promo_count, PromoCount::default());
    auto::check(&ctx, now).await.unwrap();
    exec(
        store,
        "UPDATE clients SET bot_unreachable = true WHERE id = $1",
        clients[2].0,
    )
    .await;
    assert_eq!(
        auto::rule(&ctx, rule.id).await.unwrap().promo_count,
        PromoCount::default()
    );
    send(&ctx, store, &sender).await;
    auto::check(&ctx, now_of(store).await).await.unwrap();
    let used = code_of(store, clients[0]).await;
    let held = code_of(store, clients[1]).await;
    for (promo, client, status) in [
        (used.id, clients[0], "used"),
        (held.id, clients[1], "reserved"),
    ] {
        let mut conn = store.conn().await.unwrap();
        sqlx::query(
            "INSERT INTO promo_redemptions (promo_id, client_id, status, reserved_until) \
             VALUES ($1, $2, $3, now() + interval '1 hour')",
        )
        .bind(promo)
        .bind(client.0)
        .bind(status)
        .execute(conn.conn())
        .await
        .unwrap();
    }
    let counted = PromoCount { issued: 2, used: 1 };
    assert_eq!(
        auto::rule(&ctx, rule.id).await.unwrap().promo_count,
        counted
    );
    let items = rules(&ctx).await.unwrap();
    let of = |id: i64| items.iter().find(|item| item.id == id).unwrap();
    assert_eq!(of(rule.id).promo_count, counted);
    assert_eq!(of(other.id).promo_count, PromoCount::default());
    db.cleanup().await;
}

#[tokio::test]
async fn админка_считает_начинает_и_останавливает_отправку() {
    let Some(db) = test_store().await else {
        return;
    };
    owner(&db).await;
    let store = &db.store;
    let ctx = context_with(store, Some(FakeSender::new()), None);
    let now = now_of(store).await;
    let gone = tg_client(store, 8201).await;
    lapse(store, gone, 100, now).await;
    let rule = create_rule(&ctx, &plain_draft(Trigger::Lapsed, 30), None)
        .await
        .unwrap();
    let registry = Arc::new(ModuleRegistry::new(crate::catalog::all()).unwrap());
    let router = registry.admin_router(ctx.clone());
    let call = async |method: &str, uri: String, role: AdminRole, body: serde_json::Value| {
        let request = Request::builder()
            .method(method)
            .uri(format!("/broadcast{uri}"))
            .extension(admin(role))
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        let response = router.clone().oneshot(request).await.unwrap();
        (response.status(), json_of(response).await)
    };
    let body = serde_json::json!({
        "trigger": "lapsed", "amount": 30, "unit": "days", "channel": "bot", "id": rule.id, "audience": null,
    });
    let id = rule.id;
    for (method, uri, body) in [
        ("POST", "/auto/earlier".to_string(), body.clone()),
        (
            "POST",
            format!("/auto/{id}/catch-up"),
            serde_json::json!({ "expected": 1 }),
        ),
        (
            "DELETE",
            format!("/auto/{id}/catch-up"),
            serde_json::json!({}),
        ),
    ] {
        let (status, _) = call(method, uri, AdminRole::Support, body).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
    }
    let (status, found) = call("POST", "/auto/earlier".into(), AdminRole::Admin, body).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(found, serde_json::json!({ "clients": 1, "minutes": 5 }));
    let (status, bad) = call(
        "POST",
        format!("/auto/{id}/catch-up"),
        AdminRole::Admin,
        serde_json::json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{bad}");
    let (status, started) = call(
        "POST",
        format!("/auto/{id}/catch-up"),
        AdminRole::Admin,
        serde_json::json!({ "expected": 1 }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{started}");
    assert_eq!(started["catch_up"]["state"], "running");
    assert_eq!(started["catch_up"]["total"], 1);
    let (_, list) = call(
        "GET",
        "/auto".into(),
        AdminRole::Admin,
        serde_json::json!({}),
    )
    .await;
    assert_eq!(list["items"][0]["catch_up"]["state"], "running");
    assert_eq!(
        list["items"][0]["promo_count"],
        serde_json::json!({ "issued": 0, "used": 0 })
    );
    let (status, stopped) = call(
        "DELETE",
        format!("/auto/{id}/catch-up"),
        AdminRole::Admin,
        serde_json::json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(stopped["catch_up"]["state"], "stopped");
    assert!(stopped["catch_up"]["finished_at"].is_string());
    let (status, _) = call(
        "POST",
        "/auto/999999/catch-up".into(),
        AdminRole::Admin,
        serde_json::json!({ "expected": 1 }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    db.cleanup().await;
}
