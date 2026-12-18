use super::auto::{self, Delay, RuleDraft, Trigger, Unit};
use super::site_tests::rows;
use super::tests::{
    FakeMail, FakeSender, context_with, draft, fast, fast_mail, mail_client, spawn_engine,
    spawn_mail, tg_client, wait_status,
};
use super::*;
use sn_store::Store;
use sn_store::testing::test_store;
use std::collections::HashSet;
use std::time::{Duration as Wait, Instant};

fn minutes_rule(amount: u16, channel: Channel) -> RuleDraft {
    RuleDraft {
        trigger: Trigger::Expiring,
        amount,
        unit: Unit::Minutes,
        percent: None,
        with_autorenew: false,
        channel,
        subject: (channel != Channel::Bot).then(|| "Подписка заканчивается".to_string()),
        text: "Осталось совсем мало".into(),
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

async fn now_of(store: &Store) -> DateTime<Utc> {
    let mut conn = store.conn().await.unwrap();
    crate::catalog::db_now(&mut conn).await.unwrap()
}

async fn paid(store: &Store, client: ClientId, left: Span) {
    let mut conn = store.conn().await.unwrap();
    sqlx::query(
        "INSERT INTO subscriptions (client_id, kind, expire_at, first_connected_at) \
         VALUES ($1, 'paid', now() + make_interval(secs => $2), now())",
    )
    .bind(client.0)
    .bind(left.num_seconds() as f64)
    .execute(conn.conn())
    .await
    .unwrap();
}

async fn run(store: &Store, sql: &str, id: i64) {
    let mut conn = store.conn().await.unwrap();
    sqlx::query(sql)
        .bind(id)
        .execute(conn.conn())
        .await
        .unwrap();
}

async fn states(store: &Store, rule: i64) -> Vec<(i64, String, Option<String>, bool)> {
    let mut conn = store.conn().await.unwrap();
    sqlx::query_as(
        "SELECT r.client_id, r.state, r.error, r.not_after IS NOT NULL FROM broadcast_recipients r \
         JOIN broadcasts b ON b.id = r.broadcast_id WHERE b.rule_id = $1 ORDER BY r.client_id",
    )
    .bind(rule)
    .fetch_all(conn.conn())
    .await
    .unwrap()
}

async fn settled(store: &Store, rule: i64) {
    let started = Instant::now();
    loop {
        if states(store, rule)
            .await
            .iter()
            .all(|(_, state, ..)| state != "pending" && state != "sending")
        {
            return;
        }
        assert!(
            started.elapsed() < Wait::from_secs(20),
            "очередь правила {rule} не разошлась"
        );
        tokio::time::sleep(Wait::from_millis(20)).await;
    }
}

async fn finished(store: &Store, rule: i64) {
    let started = Instant::now();
    loop {
        let mut conn = store.conn().await.unwrap();
        let open: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM broadcasts WHERE rule_id = $1 AND status <> 'done'",
        )
        .bind(rule)
        .fetch_one(conn.conn())
        .await
        .unwrap();
        drop(conn);
        if open == 0 {
            return;
        }
        assert!(
            started.elapsed() < Wait::from_secs(20),
            "пачка правила {rule} не закрылась"
        );
        tokio::time::sleep(Wait::from_millis(20)).await;
    }
}

#[test]
fn минуты_принимаются_от_десяти_и_пишутся_по_русски() {
    assert_eq!(Delay::minutes(21).words(), "21 минуту");
    assert_eq!(Delay::minutes(32).words(), "32 минуты");
    assert_eq!(Delay::minutes(30).words(), "30 минут");
    assert_eq!(Delay::minutes(90).span(), Span::minutes(90));
    assert!(Delay::minutes(90).urgent() && !Delay::hours(1).urgent() && !Delay::days(0).urgent());
    assert_eq!(Unit::default(), Unit::Days);
    assert_eq!(Unit::parse("minutes"), Some(Unit::Minutes));
}

#[tokio::test]
async fn минутное_правило_проверяет_число_и_событие() {
    let Some(db) = test_store().await else {
        return;
    };
    let ctx = context_with(&db.store, Some(FakeSender::new()), None);
    for amount in [0, 9, 10_081] {
        let err = create_rule(&ctx, &minutes_rule(amount, Channel::Bot), None)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("минут"), "{amount}: {err}");
    }
    for trigger in [Trigger::TrialExpiring, Trigger::Expired, Trigger::Idle] {
        let mut other = minutes_rule(30, Channel::Bot);
        other.trigger = trigger;
        assert!(
            create_rule(&ctx, &other, None).await.is_err(),
            "{trigger:?}"
        );
    }
    let lowest = create_rule(&ctx, &minutes_rule(10, Channel::Bot), None)
        .await
        .unwrap();
    assert_eq!(lowest.timing, "за 10 минут до окончания");
    create_rule(&ctx, &minutes_rule(10_080, Channel::Bot), None)
        .await
        .unwrap();
    let options = options(&ctx).await.unwrap().auto;
    assert_eq!((options.minutes_min, options.minutes_max), (10, 10_080));
    let by_minutes: Vec<Trigger> = options
        .triggers
        .iter()
        .filter(|t| t.minutes)
        .map(|t| t.key)
        .collect();
    assert_eq!(by_minutes, vec![Trigger::Expiring]);
    db.cleanup().await;
}

#[tokio::test]
async fn минутное_сообщение_не_ждёт_конца_большой_рассылки() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let sender = FakeSender::slow(Wait::from_millis(15));
    let ctx = context_with(store, Some(sender.clone()), None);
    for chat in 70_001..70_121 {
        tg_client(store, chat).await;
    }
    let soon = tg_client(store, 70_200).await;
    paid(store, soon, Span::minutes(20)).await;
    let big = create(&ctx, &draft("Большая рассылка", Audience::All), None)
        .await
        .unwrap();
    start(&ctx, big.id, None, None).await.unwrap();
    let rule = create_rule(&ctx, &minutes_rule(30, Channel::Bot), None)
        .await
        .unwrap();
    let config = EngineConfig {
        per_second: 40,
        in_flight: 2,
        ..fast()
    };
    let engine = spawn_engine(&ctx, &sender, config);
    let started = Instant::now();
    while sender.sent().len() < 5 {
        assert!(started.elapsed() < Wait::from_secs(10));
        tokio::time::sleep(Wait::from_millis(5)).await;
    }
    let found = auto::check(&ctx, now_of(store).await).await.unwrap();
    assert_eq!((found.cases, found.queued), (1, 1));
    settled(store, rule.id).await;
    let before = sender.sent().len();
    assert!(before < 100, "срочное сообщение ушло только после {before}");
    let done = wait_status(store, big.id, Status::Done).await;
    engine.stop().await;
    assert_eq!(done.progress.sent, 121);
    let sent = sender.sent();
    let urgent: Vec<i64> = sent
        .iter()
        .filter(|s| s.html == "Осталось совсем мало")
        .map(|s| s.chat)
        .collect();
    assert_eq!(urgent, vec![70_200]);
    let big: Vec<i64> = sent
        .iter()
        .filter(|s| s.html == "Большая рассылка")
        .map(|s| s.chat)
        .collect();
    assert_eq!(big.len(), 121);
    assert_eq!(big.iter().collect::<HashSet<_>>().len(), 121);
    db.cleanup().await;
}

#[tokio::test]
async fn после_простоя_опоздавшее_не_уходит_а_успевающее_уходит() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let sender = FakeSender::new();
    let ctx = context_with(store, Some(sender.clone()), None);
    let late = tg_client(store, 71_001).await;
    let renewed = tg_client(store, 71_002).await;
    let fine = tg_client(store, 71_003).await;
    for client in [late, renewed, fine] {
        paid(store, client, Span::minutes(25)).await;
    }
    let rule = create_rule(&ctx, &minutes_rule(30, Channel::Bot), None)
        .await
        .unwrap();
    assert_eq!(
        auto::check(&ctx, now_of(store).await).await.unwrap().queued,
        3
    );
    assert!(
        states(store, rule.id)
            .await
            .iter()
            .all(|(_, state, _, deadline)| state == "pending" && *deadline)
    );
    run(
        store,
        "UPDATE subscriptions SET expire_at = now() - interval '5 minutes' WHERE client_id = $1",
        late.0,
    )
    .await;
    run(
        store,
        "UPDATE broadcast_recipients SET not_after = now() - interval '5 minutes' WHERE client_id = $1",
        late.0,
    )
    .await;
    run(
        store,
        "UPDATE subscriptions SET expire_at = expire_at + interval '30 days' WHERE client_id = $1",
        renewed.0,
    )
    .await;
    let engine = spawn_engine(&ctx, &sender, fast());
    settled(store, rule.id).await;
    finished(store, rule.id).await;
    engine.stop().await;
    assert_eq!(sender.chats(), vec![71_003]);
    let after = states(store, rule.id).await;
    let of = |client: ClientId| {
        after
            .iter()
            .find(|(id, ..)| *id == client.0)
            .map(|(_, state, error, _)| (state.as_str(), error.as_deref()))
            .unwrap()
    };
    assert_eq!(of(late), ("skipped", Some(store::LATE)));
    assert_eq!(of(renewed), ("skipped", Some(store::RENEWED)));
    assert_eq!(of(fine), ("sent", None));
    let stats = auto::rule(&ctx, rule.id).await.unwrap().stats;
    assert_eq!((stats.progress.sent, stats.progress.skipped), (1, 2));
    assert_eq!(
        auto::check(&ctx, now_of(store).await).await.unwrap().cases,
        0
    );
    db.cleanup().await;
}

#[tokio::test]
async fn если_подписка_кончилась_за_время_простоя_правило_не_срабатывает() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let sender = FakeSender::new();
    let ctx = context_with(store, Some(sender.clone()), None);
    let client = tg_client(store, 71_101).await;
    paid(store, client, Span::minutes(25)).await;
    let rule = create_rule(&ctx, &minutes_rule(15, Channel::Bot), None)
        .await
        .unwrap();
    let now = now_of(store).await;
    assert_eq!(auto::check(&ctx, now).await.unwrap().cases, 0);
    assert_eq!(
        auto::check(&ctx, now + Span::hours(2)).await.unwrap().cases,
        0
    );
    assert!(states(store, rule.id).await.is_empty());
    db.cleanup().await;
}

#[tokio::test]
async fn минутное_письмо_уходит_и_опаздывает_так_же() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let mail = FakeMail::new();
    let ctx = context_with(store, None, Some(mail.clone()));
    let late = mail_client(store, None, Some("late@example.com")).await;
    let fine = mail_client(store, None, Some("fine@example.com")).await;
    for client in [late, fine] {
        paid(store, client, Span::minutes(25)).await;
    }
    let rule = create_rule(&ctx, &minutes_rule(30, Channel::Email), None)
        .await
        .unwrap();
    auto::check(&ctx, now_of(store).await).await.unwrap();
    run(
        store,
        "UPDATE broadcast_recipients SET not_after = now() - interval '1 minute' WHERE client_id = $1",
        late.0,
    )
    .await;
    let engine = spawn_mail(&ctx, &mail, fast_mail());
    settled(store, rule.id).await;
    engine.stop().await;
    let to: Vec<String> = mail.mailed().into_iter().map(|m| m.to).collect();
    assert_eq!(to, vec!["fine@example.com".to_string()]);
    db.cleanup().await;
}

#[tokio::test]
async fn правила_на_часы_и_дни_работают_без_срока_и_по_старому_порядку() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let sender = FakeSender::new();
    let ctx = context_with(store, Some(sender.clone()), None);
    let client = tg_client(store, 71_201).await;
    paid(store, client, Span::minutes(50)).await;
    let mut hourly = minutes_rule(1, Channel::Bot);
    hourly.unit = Unit::Hours;
    let rule = create_rule(&ctx, &hourly, None).await.unwrap();
    auto::check(&ctx, now_of(store).await).await.unwrap();
    let queued = states(store, rule.id).await;
    assert_eq!(queued.len(), 1);
    assert!(!queued[0].3, "у обычного правила появился крайний срок");
    let mut conn = store.conn().await.unwrap();
    assert_eq!(
        store::urgent(&mut conn, Lane::Bot, false).await.unwrap(),
        None
    );
    assert_eq!(store::drop_late(&mut conn, Lane::Bot).await.unwrap(), 0);
    drop(conn);
    run(
        store,
        "UPDATE subscriptions SET expire_at = now() - interval '5 minutes' WHERE client_id = $1",
        client.0,
    )
    .await;
    let engine = spawn_engine(&ctx, &sender, fast());
    settled(store, rule.id).await;
    engine.stop().await;
    assert_eq!(sender.chats(), vec![71_201]);
    assert_eq!(rows(store, "broadcast_lists").await, 0);
    db.cleanup().await;
}
