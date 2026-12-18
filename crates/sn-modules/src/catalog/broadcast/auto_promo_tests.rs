use super::auto::{self, Localized, RuleDraft, Trigger, Unit};
use super::auto_promo::{self, RulePromo, until};
use super::tests::{
    FakeMail, FakeSender, admin, code, context_with, fast, fast_mail, json_of, mail_client, owner,
    spawn_engine, spawn_mail, tg_client,
};
use super::*;
use crate::catalog::promo::{self, PromoError, PromoKind, PromoRejection, Purpose};
use crate::registry::ModuleRegistry;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use sn_domain::access::{AdminRole, ClientChannel, ClientPrincipal};
use sn_domain::ids::TariffId;
use sn_domain::money::Currency;
use sn_store::Store;
use sn_store::testing::test_store;
use std::time::Instant;
use tower::ServiceExt;

#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub(super) struct Issued {
    pub(super) id: i64,
    pub(super) code: String,
    owner: i64,
    percent: i32,
    active: bool,
    valid_until: Option<DateTime<Utc>>,
    per_client: i32,
    max_uses: Option<i32>,
}

pub(super) async fn now_of(store: &Store) -> DateTime<Utc> {
    let mut conn = store.conn().await.unwrap();
    crate::catalog::db_now(&mut conn).await.unwrap()
}

pub(super) async fn exec(store: &Store, sql: &str, id: i64) {
    let mut conn = store.conn().await.unwrap();
    sqlx::query(sql)
        .bind(id)
        .execute(conn.conn())
        .await
        .unwrap();
}

pub(super) async fn exec_at(store: &Store, sql: &str, id: i64, at: DateTime<Utc>) {
    let mut conn = store.conn().await.unwrap();
    sqlx::query(sql)
        .bind(id)
        .bind(at)
        .execute(conn.conn())
        .await
        .unwrap();
}

pub(super) async fn module(store: &Store, module: &str, on: bool) {
    let mut conn = store.conn().await.unwrap();
    conn.modules()
        .set_enabled(module, on, None)
        .await
        .map(|_| ())
        .unwrap();
}

pub(super) async fn sub(
    store: &Store,
    client: ClientId,
    kind: &str,
    expire_at: DateTime<Utc>,
) -> i64 {
    let mut conn = store.conn().await.unwrap();
    sqlx::query_scalar(
        "INSERT INTO subscriptions (client_id, kind, expire_at, first_connected_at) \
         VALUES ($1, $2, $3, now()) RETURNING id",
    )
    .bind(client.0)
    .bind(kind)
    .bind(expire_at)
    .fetch_one(conn.conn())
    .await
    .unwrap()
}

pub(super) async fn registered(store: &Store, client: ClientId, source: &str, at: DateTime<Utc>) {
    let mut conn = store.conn().await.unwrap();
    sqlx::query("UPDATE clients SET registration_source = $2, created_at = $3 WHERE id = $1")
        .bind(client.0)
        .bind(source)
        .bind(at)
        .execute(conn.conn())
        .await
        .unwrap();
}

pub(super) async fn quiet(store: &Store, client: ClientId, days: i64, now: DateTime<Utc>) -> i64 {
    let id = sub(store, client, "paid", now + Span::days(20)).await;
    let mut conn = store.conn().await.unwrap();
    sqlx::query("UPDATE subscriptions SET online_at = $2, synced_at = $3 WHERE id = $1")
        .bind(id)
        .bind(now - Span::days(days) - Span::hours(2))
        .bind(now)
        .execute(conn.conn())
        .await
        .unwrap();
    id
}

pub(super) async fn paid_order(store: &Store, client: ClientId, at: DateTime<Utc>) {
    let mut conn = store.conn().await.unwrap();
    sqlx::query(
        "INSERT INTO orders (client_id, kind, status, intent, quote, currency, total_minor, paid_at, fulfilled_at) \
         VALUES ($1, 'new', 'fulfilled', '{}', '{}', 'USD', 500, $2, $2)",
    )
    .bind(client.0)
    .bind(at)
    .execute(conn.conn())
    .await
    .unwrap();
}

impl Issued {
    pub(super) const fn percent(&self) -> i32 {
        self.percent
    }
}

async fn issued(store: &Store) -> Vec<Issued> {
    let mut conn = store.conn().await.unwrap();
    sqlx::query_as(
        "SELECT id, code, owner_client_id AS owner, percent, active, valid_until, per_client, max_uses \
         FROM promo_codes WHERE owner_client_id IS NOT NULL ORDER BY owner_client_id, id",
    )
    .fetch_all(conn.conn())
    .await
    .unwrap()
}

pub(super) async fn code_of(store: &Store, client: ClientId) -> Issued {
    let mut found: Vec<Issued> = issued(store)
        .await
        .into_iter()
        .filter(|i| i.owner == client.0)
        .collect();
    assert_eq!(found.len(), 1, "у клиента {} коды {found:?}", client.0);
    found.remove(0)
}

pub(super) async fn states(store: &Store) -> Vec<(i64, String)> {
    let mut conn = store.conn().await.unwrap();
    sqlx::query_as(
        "SELECT client_id, state FROM auto_broadcast_codes ORDER BY client_id, created_at",
    )
    .fetch_all(conn.conn())
    .await
    .unwrap()
}

pub(super) async fn fired(store: &Store, rule: i64) -> Vec<i64> {
    let mut conn = store.conn().await.unwrap();
    sqlx::query_scalar(
        "SELECT client_id FROM auto_broadcast_cases WHERE rule_id = $1 ORDER BY client_id",
    )
    .bind(rule)
    .fetch_all(conn.conn())
    .await
    .unwrap()
}

pub(super) async fn queue(store: &Store) -> Vec<(i64, String, String, Option<String>)> {
    let mut conn = store.conn().await.unwrap();
    sqlx::query_as(
        "SELECT client_id, channel, state, error FROM broadcast_recipients ORDER BY client_id, channel, broadcast_id",
    )
    .fetch_all(conn.conn())
    .await
    .unwrap()
}

pub(super) async fn settle(store: &Store) {
    let started = Instant::now();
    loop {
        let mut conn = store.conn().await.unwrap();
        let left: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM broadcast_recipients WHERE state IN ('pending', 'sending')",
        )
        .fetch_one(conn.conn())
        .await
        .unwrap();
        drop(conn);
        if left == 0 {
            return;
        }
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "очередь не разошлась"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

pub(super) async fn send(ctx: &ModuleContext, store: &Store, sender: &Arc<FakeSender>) {
    let engine = spawn_engine(ctx, sender, fast());
    settle(store).await;
    engine.stop().await;
}

pub(super) fn ids(clients: &[ClientId]) -> Vec<i64> {
    let mut out: Vec<i64> = clients.iter().map(|c| c.0).collect();
    out.sort_unstable();
    out
}

pub(super) fn rule_draft(trigger: Trigger, days: u16, channel: Channel) -> RuleDraft {
    RuleDraft {
        trigger,
        amount: days,
        unit: Unit::Days,
        percent: None,
        with_autorenew: false,
        channel,
        subject: (channel != Channel::Bot).then(|| "Скидка {discount} {until}".to_string()),
        text: "Возвращайтесь: {promo}".into(),
        image_id: None,
        poster_id: None,
        buttons: Vec::new(),
        en: None,
        enabled: true,
        audience: None,
        promo: Some(RulePromo::default()),
        site: None,
    }
}

pub(super) fn plain_draft(trigger: Trigger, days: u16) -> RuleDraft {
    RuleDraft {
        text: "Возвращайтесь".into(),
        promo: None,
        ..rule_draft(trigger, days, Channel::Bot)
    }
}

fn checkout() -> Purpose {
    Purpose::Checkout {
        tariff: TariffId(1),
        currency: Currency::Usd,
    }
}

pub(super) async fn lapse(store: &Store, client: ClientId, days: i64, now: DateTime<Utc>) -> i64 {
    sub(
        store,
        client,
        "paid",
        now - Span::days(days) - Span::hours(2),
    )
    .await
}

#[tokio::test]
async fn давно_не_покупал_присылает_каждому_свой_промокод() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let sender = FakeSender::new();
    let ctx = context_with(store, Some(sender.clone()), None);
    let now = now_of(store).await;
    let old = now - Span::days(200);
    let due = now - Span::days(30) - Span::hours(2);

    let paid = tg_client(store, 7001).await;
    lapse(store, paid, 30, now).await;
    let trial = tg_client(store, 7002).await;
    sub(store, trial, "trial", due).await;
    let never = tg_client(store, 7003).await;
    registered(store, never, "bot", due).await;
    let second = tg_client(store, 7004).await;
    lapse(store, second, 60, now).await;
    lapse(store, second, 30, now).await;
    let closed = tg_client(store, 7005).await;
    let closed_sub = sub(store, closed, "paid", now + Span::days(5)).await;
    exec_at(
        store,
        "UPDATE subscriptions SET ended_at = $2 WHERE id = $1",
        closed_sub,
        due,
    )
    .await;
    let bought_before = tg_client(store, 7006).await;
    registered(store, bought_before, "migration", old).await;
    lapse(store, bought_before, 30, now).await;

    let renewed = tg_client(store, 7101).await;
    lapse(store, renewed, 30, now).await;
    sub(store, renewed, "paid", now + Span::days(10)).await;
    let trying = tg_client(store, 7102).await;
    lapse(store, trying, 30, now).await;
    sub(store, trying, "trial", now + Span::days(1)).await;
    let endless = tg_client(store, 7103).await;
    lapse(store, endless, 30, now).await;
    let endless_sub = sub(store, endless, "paid", now).await;
    exec(
        store,
        "UPDATE subscriptions SET expire_at = NULL WHERE id = $1",
        endless_sub,
    )
    .await;
    let early = tg_client(store, 7104).await;
    lapse(store, early, 29, now).await;
    let long_gone = tg_client(store, 7105).await;
    lapse(store, long_gone, 40, now).await;
    let banned = tg_client(store, 7106).await;
    let banned_sub = lapse(store, banned, 30, now).await;
    exec(
        store,
        "UPDATE subscriptions SET status = 'disabled' WHERE id = $1",
        banned_sub,
    )
    .await;
    let moved = tg_client(store, 7107).await;
    registered(store, moved, "import", due).await;
    let moved_trial = tg_client(store, 7108).await;
    registered(store, moved_trial, "migration", old).await;
    sub(store, moved_trial, "trial", due).await;
    let just_registered = tg_client(store, 7109).await;
    registered(store, just_registered, "bot", now - Span::days(3)).await;

    let rule = create_rule(&ctx, &rule_draft(Trigger::Lapsed, 30, Channel::Bot), None)
        .await
        .unwrap();
    assert_eq!(rule.timing, "через 30 дней без подписки");
    let expected = [paid, trial, never, second, closed, bought_before];
    let reach = rule_reach(
        &ctx,
        &ReachQuery {
            trigger: Trigger::Lapsed,
            amount: 30,
            unit: Unit::Days,
            percent: None,
            with_autorenew: false,
            id: Some(rule.id),
            audience: None,
            promo: Some(RulePromo::default()),
        },
    )
    .await
    .unwrap();
    assert_eq!((reach.cases, reach.recipients), (6, 6));

    let report = auto::check(&ctx, now).await.unwrap();
    assert_eq!((report.cases, report.queued), (6, 6));
    assert_eq!(fired(store, rule.id).await, ids(&expected));
    assert!(issued(store).await.is_empty());
    let again = auto::check(&ctx, now).await.unwrap();
    assert_eq!(again.cases, 0);

    let before = now_of(store).await;
    send(&ctx, store, &sender).await;
    let after = now_of(store).await;
    let offset = ctx.core.core_settings().remna_offset();
    let ends = [until(before, 7, offset), until(after, 7, offset)];
    assert_eq!(sender.chats(), vec![7001, 7002, 7003, 7004, 7005, 7006]);
    let sent = sender.sent();
    let mut seen = std::collections::HashSet::new();
    for (client, chat) in expected.into_iter().zip(7001..) {
        let code = code_of(store, client).await;
        assert!(code.code.starts_with("SALE-"), "{code:?}");
        assert_eq!((code.percent, code.active), (20, true));
        assert_eq!((code.per_client, code.max_uses), (1, Some(1)));
        assert!(code.valid_until.is_some_and(|at| ends.contains(&at)));
        assert!(seen.insert(code.code.clone()));
        let message = sent.iter().find(|s| s.chat == chat).unwrap();
        assert_eq!(
            message.html,
            format!("Возвращайтесь: <code>{}</code>", code.code)
        );
    }
    auto::check(&ctx, now_of(store).await).await.unwrap();
    assert!(states(store).await.iter().all(|(_, state)| state == "sent"));

    exec_at(
        store,
        "UPDATE subscriptions SET expire_at = $2 WHERE client_id = $1",
        paid.0,
        now + Span::days(10),
    )
    .await;
    let soon = now + Span::days(40) + Span::hours(1);
    assert_eq!(auto::check(&ctx, soon).await.unwrap().queued, 1);
    let mut lapsed = ids(&expected);
    lapsed.push(renewed.0);
    lapsed.sort_unstable();
    assert_eq!(fired(store, rule.id).await, lapsed);
    exec_at(
        store,
        "UPDATE subscriptions SET expire_at = $2 WHERE client_id = $1",
        paid.0,
        now + Span::days(70),
    )
    .await;
    let later = now + Span::days(100) + Span::hours(1);
    let next = auto::check(&ctx, later).await.unwrap();
    assert!(next.queued >= 1, "{next:?}");
    assert_eq!(
        fired(store, rule.id)
            .await
            .iter()
            .filter(|c| **c == paid.0)
            .count(),
        2
    );
    db.cleanup().await;
}

#[tokio::test]
async fn давно_не_пользовался_присылает_личный_промокод() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let sender = FakeSender::new();
    let ctx = context_with(store, Some(sender.clone()), None);
    let now = now_of(store).await;
    let idle = tg_client(store, 7201).await;
    quiet(store, idle, 14, now).await;
    let busy = tg_client(store, 7202).await;
    quiet(store, busy, 2, now).await;
    let rule = create_rule(
        &ctx,
        &RuleDraft {
            promo: Some(RulePromo {
                percent: 35,
                days: 3,
                repeat_days: 30,
                ..RulePromo::default()
            }),
            ..rule_draft(Trigger::Idle, 14, Channel::Bot)
        },
        None,
    )
    .await
    .unwrap();
    let before = now_of(store).await;
    auto::check(&ctx, now).await.unwrap();
    assert_eq!(fired(store, rule.id).await, ids(&[idle]));
    send(&ctx, store, &sender).await;
    let after = now_of(store).await;
    assert_eq!(sender.chats(), vec![7201]);
    let code = code_of(store, idle).await;
    assert_eq!(code.percent, 35);
    let offset = ctx.core.core_settings().remna_offset();
    assert!(
        code.valid_until
            .is_some_and(|at| at == until(before, 3, offset) || at == until(after, 3, offset))
    );
    assert!(sender.sent()[0].html.contains(&code.code));
    db.cleanup().await;
}

#[tokio::test]
async fn код_применяет_только_тот_кому_он_пришёл() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let sender = FakeSender::new();
    let ctx = context_with(store, Some(sender.clone()), None);
    let now = now_of(store).await;
    let mine = tg_client(store, 7301).await;
    let stranger = tg_client(store, 7302).await;
    lapse(store, mine, 30, now).await;
    create_rule(&ctx, &rule_draft(Trigger::Lapsed, 30, Channel::Bot), None)
        .await
        .unwrap();
    auto::check(&ctx, now).await.unwrap();
    send(&ctx, store, &sender).await;
    let code = code_of(store, mine).await;
    let refused = promo::check(&ctx, stranger, &code.code, checkout())
        .await
        .unwrap_err();
    assert!(
        matches!(refused, PromoError::Rejected(PromoRejection::Personal)),
        "{refused:?}"
    );
    assert_eq!(PromoRejection::Personal.code(), "promo.personal");
    let said = refused.to_string();
    assert!(said.contains("личный") && !said.contains("приз"), "{said}");
    let taken = promo::check(&ctx, mine, &code.code.to_lowercase(), checkout())
        .await
        .unwrap();
    assert_eq!(taken.id, code.id);
    assert_eq!(taken.kind, PromoKind::Percent { percent: 20 });
    db.cleanup().await;
}

#[tokio::test]
async fn повтор_проверки_и_падение_не_дают_второго_кода_и_сообщения() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let sender = FakeSender::new();
    let ctx = context_with(store, Some(sender.clone()), None);
    let now = now_of(store).await;
    let crashed = tg_client(store, 7401).await;
    let flaky = tg_client(store, 7402).await;
    let throttled = tg_client(store, 7403).await;
    let failing = tg_client(store, 7404).await;
    for client in [crashed, flaky, throttled, failing] {
        lapse(store, client, 30, now).await;
    }
    sender.answer(
        7402,
        vec![Delivery::Failed {
            error: "сеть".into(),
            retry: true,
        }],
    );
    sender.answer(7403, vec![Delivery::Wait(Duration::from_millis(300))]);
    sender.answer(
        7404,
        vec![
            Delivery::Failed {
                error: "сеть".into(),
                retry: true,
            };
            8
        ],
    );
    let rule = create_rule(&ctx, &rule_draft(Trigger::Lapsed, 30, Channel::Bot), None)
        .await
        .unwrap();
    let first = auto::check(&ctx, now).await.unwrap();
    assert_eq!(first.queued, 4);

    let broadcast: i64 = {
        let mut conn = store.conn().await.unwrap();
        sqlx::query_scalar("SELECT id FROM broadcasts WHERE rule_id = $1")
            .bind(rule.id)
            .fetch_one(conn.conn())
            .await
            .unwrap()
    };
    let offered = auto_promo::offer(&ctx, Lane::Bot, broadcast, crashed)
        .await
        .unwrap();
    let repeated = auto_promo::offer(&ctx, Lane::Bot, broadcast, crashed)
        .await
        .unwrap();
    assert!(matches!(offered, auto_promo::Offer::Code(_)));
    assert_eq!(offered, repeated);
    {
        let mut conn = store.conn().await.unwrap();
        sqlx::query(
            "UPDATE broadcast_recipients SET state = 'sending', attempts = 1, claimed_at = now() \
             WHERE broadcast_id = $1 AND client_id = $2",
        )
        .bind(broadcast)
        .bind(crashed.0)
        .execute(conn.conn())
        .await
        .unwrap();
    }
    auto::check(&ctx, now).await.unwrap();

    let restarted = context_with(store, Some(sender.clone()), None);
    send(&restarted, store, &sender).await;
    let sent = sender.sent();
    let to = |chat: i64| -> Vec<String> {
        sent.iter()
            .filter(|s| s.chat == chat)
            .map(|s| s.html.clone())
            .collect()
    };
    assert!(to(7401).is_empty());
    assert_eq!(to(7402).len(), 2);
    assert_eq!(to(7403).len(), 2);
    assert!(to(7404).len() > 1);
    for (client, chat) in [(flaky, 7402), (throttled, 7403), (failing, 7404)] {
        let code = code_of(store, client).await;
        assert!(to(chat).iter().all(|html| html.contains(&code.code)));
    }
    for _ in 0..3 {
        assert_eq!(auto::check(&restarted, now).await.unwrap().cases, 0);
    }
    assert_eq!(issued(store).await.len(), 4);
    let kept = code_of(store, crashed).await;
    assert!(kept.active, "сообщение могло дойти, код остаётся рабочим");
    assert!(code_of(store, flaky).await.active);
    assert!(
        !code_of(store, failing).await.active,
        "сообщение не дошло, код погашен"
    );
    assert_eq!(
        states(store).await,
        vec![
            (crashed.0, "sent".to_string()),
            (flaky.0, "sent".to_string()),
            (throttled.0, "sent".to_string()),
            (failing.0, "dropped".to_string()),
        ]
    );
    db.cleanup().await;
}

#[tokio::test]
async fn под_двумя_правилами_клиент_получает_один_код() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let sender = FakeSender::new();
    let ctx = context_with(store, Some(sender.clone()), None);
    let now = now_of(store).await;
    let both = tg_client(store, 7501).await;
    lapse(store, both, 30, now).await;
    let first = create_rule(&ctx, &rule_draft(Trigger::Lapsed, 30, Channel::Bot), None)
        .await
        .unwrap();
    let second = create_rule(&ctx, &rule_draft(Trigger::Expired, 30, Channel::Bot), None)
        .await
        .unwrap();
    let plain = create_rule(&ctx, &plain_draft(Trigger::Expired, 30), None)
        .await
        .unwrap();
    let report = auto::check(&ctx, now).await.unwrap();
    assert_eq!(report.queued, 2);
    assert_eq!(
        fired(store, first.id).await.len() + fired(store, second.id).await.len(),
        1
    );
    assert_eq!(fired(store, plain.id).await, ids(&[both]));
    auto::check(&ctx, now).await.unwrap();
    send(&ctx, store, &sender).await;
    auto::check(&ctx, now).await.unwrap();
    send(&ctx, store, &sender).await;
    let code = code_of(store, both).await;
    let mut texts: Vec<String> = sender.sent().into_iter().map(|s| s.html).collect();
    texts.sort();
    assert_eq!(
        texts,
        vec![
            "Возвращайтесь".to_string(),
            format!("Возвращайтесь: <code>{}</code>", code.code)
        ]
    );
    db.cleanup().await;
}

#[tokio::test]
async fn новый_код_не_чаще_заданного_и_не_раньше_чем_закончится_прежний() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let sender = FakeSender::new();
    let ctx = context_with(store, Some(sender.clone()), None);
    let now = now_of(store).await;
    let recent = tg_client(store, 7601).await;
    let rested = tg_client(store, 7602).await;
    let holding = tg_client(store, 7603).await;
    let spent = tg_client(store, 7604).await;
    let disabled = tg_client(store, 7605).await;
    let everyone = [recent, rested, holding, spent, disabled];
    for client in everyone {
        lapse(store, client, 30, now).await;
    }
    let rule = create_rule(&ctx, &rule_draft(Trigger::Lapsed, 30, Channel::Bot), None)
        .await
        .unwrap();
    auto::check(&ctx, now).await.unwrap();
    send(&ctx, store, &sender).await;
    auto::check(&ctx, now).await.unwrap();
    assert_eq!(issued(store).await.len(), 5);

    for (client, days) in [
        (recent, 89),
        (rested, 91),
        (holding, 200),
        (spent, 200),
        (disabled, 200),
    ] {
        exec_at(
            store,
            "UPDATE auto_broadcast_codes SET issued_at = $2 WHERE client_id = $1",
            client.0,
            now - Span::days(days),
        )
        .await;
        let over = client != holding && client != spent && client != disabled;
        exec_at(
            store,
            "UPDATE promo_codes SET valid_until = $2 WHERE owner_client_id = $1",
            client.0,
            if over {
                now - Span::days(days - 7)
            } else {
                now + Span::days(30)
            },
        )
        .await;
    }
    let used = code_of(store, spent).await;
    {
        let mut conn = store.conn().await.unwrap();
        sqlx::query(
            "INSERT INTO promo_redemptions (promo_id, client_id, status, used_at) VALUES ($1, $2, 'used', now())",
        )
        .bind(used.id)
        .bind(spent.0)
        .execute(conn.conn())
        .await
        .unwrap();
    }
    exec(
        store,
        "UPDATE promo_codes SET active = false, disabled_at = now() WHERE owner_client_id = $1",
        disabled.0,
    )
    .await;
    let mut conn = store.conn().await.unwrap();
    sqlx::query("DELETE FROM auto_broadcast_cases")
        .execute(conn.conn())
        .await
        .unwrap();
    sqlx::query("UPDATE broadcasts SET rule_day = rule_day - 1")
        .execute(conn.conn())
        .await
        .unwrap();
    drop(conn);
    let report = auto::check(&ctx, now).await.unwrap();
    assert_eq!(report.queued, 3);
    assert_eq!(fired(store, rule.id).await, ids(&[rested, spent, disabled]));
    db.cleanup().await;
}

#[tokio::test]
async fn остановившим_бота_и_отписавшимся_код_не_выдаётся() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let sender = FakeSender::new();
    let mail = FakeMail::new();
    let ctx = context_with(store, Some(sender.clone()), Some(mail.clone()));
    let now = now_of(store).await;
    let stopped = mail_client(store, Some(7701), None).await;
    let gone = mail_client(store, None, Some("gone@example.com")).await;
    let left = mail_client(store, Some(7703), None).await;
    let unsubscribed = mail_client(store, None, Some("later@example.com")).await;
    let refused = mail_client(store, Some(7705), None).await;
    let half = mail_client(store, Some(7706), Some("half@example.com")).await;
    let nowhere = mail_client(store, None, None).await;
    for client in [stopped, gone, left, unsubscribed, refused, half, nowhere] {
        lapse(store, client, 30, now).await;
    }
    for client in [stopped, half] {
        exec(
            store,
            "UPDATE clients SET bot_unreachable = true WHERE id = $1",
            client.0,
        )
        .await;
    }
    let unsubscribe = async |email: &str| {
        let mut conn = store.conn().await.unwrap();
        sqlx::query("INSERT INTO broadcast_unsubscribes (email) VALUES ($1)")
            .bind(email)
            .execute(conn.conn())
            .await
            .unwrap();
    };
    unsubscribe("gone@example.com").await;
    sender.answer(7705, vec![Delivery::Blocked("остановлен".into())]);
    let rule = create_rule(&ctx, &rule_draft(Trigger::Lapsed, 30, Channel::Both), None)
        .await
        .unwrap();
    let report = auto::check(&ctx, now).await.unwrap();
    assert_eq!((report.cases, report.queued), (7, 4));
    assert_eq!(
        states(store)
            .await
            .into_iter()
            .map(|(client, _)| client)
            .collect::<Vec<_>>(),
        ids(&[left, unsubscribed, refused, half])
    );
    exec(
        store,
        "UPDATE clients SET bot_unreachable = true WHERE id = $1",
        left.0,
    )
    .await;
    unsubscribe("later@example.com").await;
    let bot = spawn_engine(&ctx, &sender, fast());
    let letters = spawn_mail(&ctx, &mail, fast_mail());
    settle(store).await;
    bot.stop().await;
    letters.stop().await;
    assert_eq!(sender.chats(), vec![7705]);
    let mailed = mail.mailed();
    assert_eq!(
        mailed.iter().map(|m| m.to.as_str()).collect::<Vec<_>>(),
        vec!["half@example.com"]
    );
    auto::check(&ctx, now).await.unwrap();
    let codes = issued(store).await;
    assert_eq!(
        codes
            .iter()
            .map(|c| (c.owner, c.active))
            .collect::<Vec<_>>(),
        vec![(refused.0, false), (half.0, true)]
    );
    assert_eq!(
        states(store).await,
        vec![
            (left.0, "dropped".to_string()),
            (unsubscribed.0, "dropped".to_string()),
            (refused.0, "dropped".to_string()),
            (half.0, "sent".to_string()),
        ]
    );
    let rows = queue(store).await;
    let reason = |client: ClientId| {
        rows.iter()
            .find(|(id, ..)| *id == client.0)
            .and_then(|(.., error)| error.clone())
            .unwrap_or_default()
    };
    assert_eq!(reason(left), "Клиент остановил бота до отправки");
    assert_eq!(reason(unsubscribed), "Клиент отписался до отправки");
    assert_eq!(auto::rule(&ctx, rule.id).await.unwrap().stats.cases, 7);
    db.cleanup().await;
}

#[tokio::test]
async fn купившему_до_отправки_сообщение_не_уходит() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let sender = FakeSender::new();
    let ctx = context_with(store, Some(sender.clone()), None);
    let now = now_of(store).await;
    let bought = tg_client(store, 7801).await;
    let trying = tg_client(store, 7802).await;
    let waiting = tg_client(store, 7803).await;
    let blocked = tg_client(store, 7804).await;
    for client in [bought, trying, waiting, blocked] {
        lapse(store, client, 30, now).await;
    }
    create_rule(&ctx, &rule_draft(Trigger::Lapsed, 30, Channel::Bot), None)
        .await
        .unwrap();
    assert_eq!(auto::check(&ctx, now).await.unwrap().queued, 4);
    paid_order(store, bought, now_of(store).await).await;
    sub(store, trying, "trial", now + Span::days(1)).await;
    exec(
        store,
        "UPDATE clients SET status = 'blocked' WHERE id = $1",
        blocked.0,
    )
    .await;
    send(&ctx, store, &sender).await;
    assert_eq!(sender.chats(), vec![7803]);
    assert_eq!(code_of(store, waiting).await.percent, 20);
    assert_eq!(issued(store).await.len(), 1);
    let rows = queue(store).await;
    let found: Vec<(i64, &str, Option<&str>)> = rows
        .iter()
        .map(|(client, _, state, error)| (*client, state.as_str(), error.as_deref()))
        .collect();
    assert_eq!(
        found,
        vec![
            (
                bought.0,
                "skipped",
                Some("Клиент купил подписку до отправки")
            ),
            (trying.0, "skipped", Some("У клиента уже есть подписка")),
            (waiting.0, "sent", None),
            (
                blocked.0,
                "skipped",
                Some("Аккаунт клиента закрыт или заблокирован")
            ),
        ]
    );
    auto::check(&ctx, now).await.unwrap();
    assert_eq!(
        states(store).await,
        vec![
            (bought.0, "dropped".to_string()),
            (trying.0, "dropped".to_string()),
            (waiting.0, "sent".to_string()),
            (blocked.0, "dropped".to_string()),
        ]
    );
    db.cleanup().await;
}

#[tokio::test]
async fn выключенное_правило_гасит_неотправленные_коды() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let sender = FakeSender::new();
    let ctx = context_with(store, Some(sender.clone()), None);
    let now = now_of(store).await;
    let queued = tg_client(store, 7901).await;
    let prepared = tg_client(store, 7902).await;
    let got = tg_client(store, 7903).await;
    for client in [queued, prepared, got] {
        lapse(store, client, 30, now).await;
    }
    let rule = create_rule(&ctx, &rule_draft(Trigger::Lapsed, 30, Channel::Bot), None)
        .await
        .unwrap();
    auto::check(&ctx, now).await.unwrap();
    let mut conn = store.conn().await.unwrap();
    let broadcast: i64 = sqlx::query_scalar("SELECT id FROM broadcasts WHERE rule_id = $1")
        .bind(rule.id)
        .fetch_one(conn.conn())
        .await
        .unwrap();
    drop(conn);
    for client in [prepared, got] {
        let offer = auto_promo::offer(&ctx, Lane::Bot, broadcast, client)
            .await
            .unwrap();
        assert!(matches!(offer, auto_promo::Offer::Code(_)));
    }
    exec(
        store,
        "UPDATE broadcast_recipients SET state = 'sent', done_at = now() WHERE client_id = $1",
        got.0,
    )
    .await;
    switch_rule(&ctx, rule.id, false, None).await.unwrap();
    assert_eq!(
        states(store).await,
        vec![
            (queued.0, "dropped".to_string()),
            (prepared.0, "dropped".to_string()),
            (got.0, "sent".to_string()),
        ]
    );
    assert!(!code_of(store, prepared).await.active);
    assert!(code_of(store, got).await.active);
    send(&ctx, store, &sender).await;
    assert!(sender.sent().is_empty());

    switch_rule(&ctx, rule.id, true, None).await.unwrap();
    auto::check(&ctx, now).await.unwrap();
    send(&ctx, store, &sender).await;
    assert!(sender.sent().is_empty(), "тот же случай второй раз не идёт");

    let removed = tg_client(store, 7904).await;
    lapse(store, removed, 30, now).await;
    auto::check(&ctx, now).await.unwrap();
    delete_rule(&ctx, rule.id, None).await.unwrap();
    send(&ctx, store, &sender).await;
    assert!(sender.sent().is_empty());
    assert_eq!(
        states(store).await.last().unwrap(),
        &(removed.0, "dropped".to_string())
    );
    assert_eq!(issued(store).await.len(), 2);
    db.cleanup().await;
}

#[tokio::test]
async fn правило_с_промокодом_ждёт_модуль_промокодов() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let sender = FakeSender::new();
    let ctx = context_with(store, Some(sender.clone()), None);
    let now = now_of(store).await;
    module(store, "promo", false).await;
    let draft = rule_draft(Trigger::Lapsed, 30, Channel::Bot);
    assert_eq!(
        code(create_rule(&ctx, &draft, None).await.unwrap_err()),
        "broadcast.promo"
    );
    let parked = create_rule(
        &ctx,
        &RuleDraft {
            enabled: false,
            ..draft.clone()
        },
        None,
    )
    .await
    .unwrap();
    assert_eq!(
        code(switch_rule(&ctx, parked.id, true, None).await.unwrap_err()),
        "broadcast.promo"
    );
    let plain = create_rule(&ctx, &plain_draft(Trigger::Lapsed, 30), None)
        .await
        .unwrap();
    assert!(plain.enabled);
    assert_eq!(
        code(update_rule(&ctx, plain.id, &draft, None).await.unwrap_err()),
        "broadcast.promo"
    );
    delete_rule(&ctx, plain.id, None).await.unwrap();

    module(store, "promo", true).await;
    switch_rule(&ctx, parked.id, true, None).await.unwrap();
    let first = tg_client(store, 8001).await;
    lapse(store, first, 30, now).await;
    assert_eq!(auto::check(&ctx, now).await.unwrap().queued, 1);
    module(store, "promo", false).await;
    let second = tg_client(store, 8002).await;
    lapse(store, second, 30, now).await;
    assert_eq!(auto::check(&ctx, now).await.unwrap().cases, 0);
    let notice = auto::rule(&ctx, parked.id).await.unwrap().notice;
    assert_eq!(notice.as_deref(), Some(auto_promo::WAITING));
    let engine = spawn_engine(&ctx, &sender, fast());
    tokio::time::sleep(Duration::from_millis(400)).await;
    engine.stop().await;
    assert!(sender.sent().is_empty());
    assert!(issued(store).await.is_empty());
    assert!(
        queue(store)
            .await
            .iter()
            .all(|(_, _, state, _)| state == "pending")
    );

    module(store, "promo", true).await;
    assert_eq!(auto::check(&ctx, now).await.unwrap().queued, 1);
    assert_eq!(auto::rule(&ctx, parked.id).await.unwrap().notice, None);
    send(&ctx, store, &sender).await;
    assert_eq!(sender.chats(), vec![8001, 8002]);
    db.cleanup().await;
}

#[tokio::test]
async fn в_бот_и_на_почту_уходит_один_и_тот_же_код() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let sender = FakeSender::new();
    let mail = FakeMail::new();
    let ctx = context_with(store, Some(sender.clone()), Some(mail.clone()));
    let now = now_of(store).await;
    let client = mail_client(store, Some(8101), Some("both@example.com")).await;
    lapse(store, client, 30, now).await;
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
    let english = mail_client(store, Some(8102), Some("english@example.com")).await;
    exec(
        store,
        "UPDATE clients SET locale = 'en' WHERE id = $1",
        english.0,
    )
    .await;
    lapse(store, english, 30, now).await;
    let mut draft = rule_draft(Trigger::Lapsed, 30, Channel::Both);
    draft.en = Some(Localized {
        subject: Some("{discount} off".into()),
        text: "Come back".into(),
        buttons: Vec::new(),
    });
    create_rule(&ctx, &draft, None).await.unwrap();
    auto::check(&ctx, now).await.unwrap();
    let bot = spawn_engine(&ctx, &sender, fast());
    let letters = spawn_mail(&ctx, &mail, fast_mail());
    settle(store).await;
    bot.stop().await;
    letters.stop().await;
    auto::check(&ctx, now).await.unwrap();

    let code = code_of(store, client).await;
    let until = until_of(&ctx, &code, sn_domain::client::Locale::Ru);
    let sent = sender.sent();
    let ru = sent.iter().find(|s| s.chat == 8101).unwrap();
    assert_eq!(
        ru.html,
        format!("Возвращайтесь: <code>{}</code>", code.code)
    );
    let mailed = mail.mailed();
    let letter = mailed.iter().find(|m| m.to == "both@example.com").unwrap();
    assert_eq!(letter.subject, format!("Скидка 20% {until}"));
    assert!(letter.html.contains(&code.code));
    assert!(letter.text.contains(&code.code));
    assert!(!letter.html.contains("{promo}") && !letter.text.contains("<code>"));

    let code = code_of(store, english).await;
    let until = until_of(&ctx, &code, sn_domain::client::Locale::En);
    let en = sent.iter().find(|s| s.chat == 8102).unwrap();
    assert_eq!(
        en.html,
        format!(
            "Come back\n\nYour promo code: <code>{}</code> — 20% off, valid {until}.",
            code.code
        )
    );
    let letter = mailed
        .iter()
        .find(|m| m.to == "english@example.com")
        .unwrap();
    assert_eq!(letter.subject, "20% off");
    assert!(letter.html.contains(&code.code));
    assert_eq!(issued(store).await.len(), 2);
    db.cleanup().await;
}

pub(super) fn until_of(
    ctx: &ModuleContext,
    code: &Issued,
    locale: sn_domain::client::Locale,
) -> String {
    sn_domain::promotion::until_text(
        code.valid_until.unwrap(),
        ctx.core.core_settings().remna_offset(),
        locale,
        Utc::now(),
    )
}

#[tokio::test]
async fn проверка_на_себе_показывает_пример_и_не_создаёт_промокод() {
    let Some(db) = test_store().await else {
        return;
    };
    owner(&db).await;
    let store = &db.store;
    let sender = FakeSender::new();
    let mail = FakeMail::new();
    let ctx = context_with(store, Some(sender.clone()), Some(mail.clone()));
    let me = tg_client(store, 8201).await;
    let registry = Arc::new(ModuleRegistry::new(crate::catalog::all()).unwrap());
    let router = registry.admin_router(ctx.clone());
    let call = |uri: &str, body: serde_json::Value| {
        Request::builder()
            .method("POST")
            .uri(format!("/broadcast{uri}"))
            .extension(admin(AdminRole::Admin))
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap()
    };
    let promo = serde_json::json!({ "percent": 30, "days": 5 });
    let tested = router
        .clone()
        .oneshot(call(
            "/test",
            serde_json::json!({
                "client_id": me.0, "text": "Скидка **{discount}**: {promo}", "promo": promo
            }),
        ))
        .await
        .unwrap();
    assert_eq!(tested.status(), StatusCode::OK);
    let english = router
        .clone()
        .oneshot(call(
            "/test",
            serde_json::json!({
                "client_id": me.0, "text": "Come back", "promo": promo, "locale": "en"
            }),
        ))
        .await
        .unwrap();
    assert_eq!(english.status(), StatusCode::OK);
    let texts: Vec<String> = sender.sent().into_iter().map(|s| s.html).collect();
    assert_eq!(texts.len(), 2);
    assert!(texts[0].contains("30%") && texts[0].contains("<code>SALE-ПРИМЕР</code>"));
    assert!(
        texts[1].starts_with("Come back\n\nYour promo code: <code>SALE-EXAMPLE</code> — 30% off"),
        "{}",
        texts[1]
    );
    let letter = json_of(
        router
            .clone()
            .oneshot(call(
                "/letter",
                serde_json::json!({
                    "subject": "Скидка {discount}", "text": "Держите {promo}", "promo": promo
                }),
            ))
            .await
            .unwrap(),
    )
    .await;
    let shown = letter.to_string();
    assert!(shown.contains("SALE-ПРИМЕР"), "{shown}");
    let wrong = router
        .oneshot(call(
            "/test",
            serde_json::json!({
                "client_id": me.0, "text": "Привет", "promo": { "percent": 100, "days": 5 }
            }),
        ))
        .await
        .unwrap();
    assert_eq!(wrong.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(issued(store).await.is_empty());
    assert!(states(store).await.is_empty());
    db.cleanup().await;
}

#[tokio::test]
async fn готовые_правила_с_промокодом_всегда_выключены() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let ctx = context_with(store, Some(FakeSender::new()), None);
    let now = now_of(store).await;
    let seeded = seed_presets(&ctx).await.unwrap();
    assert!(seeded.enabled, "установка новая");
    let by_hand = async || -> Vec<(String, bool, Option<RulePromo>)> {
        auto::rules(&ctx)
            .await
            .unwrap()
            .into_iter()
            .filter(|rule| !rule.bulk)
            .map(|rule| (rule.preset.unwrap(), rule.enabled, rule.promo))
            .collect()
    };
    let mut found = by_hand().await;
    found.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(
        found,
        vec![
            ("idle".to_string(), false, Some(RulePromo::default())),
            ("lapsed".to_string(), false, Some(RulePromo::default())),
        ]
    );
    let items = auto::rules(&ctx).await.unwrap();
    assert_eq!(items.len(), 7);
    let lapsed = items
        .iter()
        .find(|i| i.preset.as_deref() == Some("lapsed"))
        .unwrap();
    assert_eq!(lapsed.timing, "через 30 дней без подписки");
    assert!(lapsed.english);
    let idle = items
        .iter()
        .find(|i| i.preset.as_deref() == Some("idle"))
        .unwrap();
    assert_eq!((idle.trigger, idle.amount), (Trigger::Idle, 14));

    assert!(enable_presets(&ctx, None).await.unwrap().is_empty());
    assert!(by_hand().await.iter().all(|(_, enabled, _)| !enabled));
    let without = RuleDraft {
        enabled: false,
        ..plain_draft(Trigger::Lapsed, 30)
    };
    update_rule(&ctx, lapsed.id, &without, None).await.unwrap();
    let welcome = items
        .iter()
        .find(|i| i.preset.as_deref() == Some("no_subscription"))
        .unwrap();
    let gifted = RuleDraft {
        enabled: false,
        ..rule_draft(Trigger::NoSubscription, 1, Channel::Bot)
    };
    update_rule(&ctx, welcome.id, &gifted, None).await.unwrap();
    assert!(enable_presets(&ctx, None).await.unwrap().is_empty());
    assert!(by_hand().await.iter().all(|(_, enabled, _)| !enabled));
    assert_eq!(by_hand().await.len(), 3);

    let gone = tg_client(store, 8301).await;
    lapse(store, gone, 30, now).await;
    auto::check(&ctx, now).await.unwrap();
    assert!(states(store).await.is_empty());
    assert!(issued(store).await.is_empty());
    db.cleanup().await;
}

#[test]
fn тексты_готовых_правил_с_промокодом_умещаются_вместе_с_кодом() {
    let now: DateTime<Utc> = "2026-12-10T12:00:00Z".parse().unwrap();
    for preset in super::presets::PRESETS.iter().filter(|p| p.by_hand) {
        let content = super::presets::content(preset, super::presets::Shop::default());
        let promo = content.promo.unwrap();
        assert_eq!(promo, RulePromo::default());
        assert!(content.text.contains("{promo}"), "{}", preset.key);
        let english = content.en.unwrap();
        assert!(english.text.contains("{promo}"), "{}", preset.key);
        for (locale, text) in [
            (sn_domain::client::Locale::Ru, &content.text),
            (sn_domain::client::Locale::En, &english.text),
        ] {
            let words = auto_promo::Words::example(
                &promo,
                locale,
                chrono::FixedOffset::east_opt(3 * 3600).unwrap(),
                now,
            );
            let shown = words.html(text);
            assert!(clean_text(&shown, false).is_ok(), "{shown}");
            assert!(!shown.contains('{'), "{shown}");
            assert_eq!(shown.matches("<code>").count(), 1, "{shown}");
        }
    }
}

#[tokio::test]
async fn правило_без_промокода_работает_как_раньше() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let sender = FakeSender::new();
    let ctx = context_with(store, Some(sender.clone()), None);
    let now = now_of(store).await;
    module(store, "promo", false).await;
    let client = tg_client(store, 8401).await;
    lapse(store, client, 30, now).await;
    let mut draft = plain_draft(Trigger::Expired, 30);
    draft.text = "Подписка закончилась, {имя}".into();
    let rule = create_rule(&ctx, &draft, None).await.unwrap();
    assert_eq!(rule.promo, None);
    auto::check(&ctx, now).await.unwrap();
    send(&ctx, store, &sender).await;
    assert_eq!(sender.sent()[0].html, "Подписка закончилась, {имя}");
    assert!(states(store).await.is_empty());
    assert!(issued(store).await.is_empty());
    let before = auto::rule(&ctx, rule.id).await.unwrap();
    let saved = update_rule(&ctx, rule.id, &draft, None).await.unwrap();
    assert_eq!((saved.text, saved.promo), (before.text, None));
    draft.text = "Скидка: {promo}".into();
    let err = update_rule(&ctx, rule.id, &draft, None).await.unwrap_err();
    assert!(err.to_string().contains("{promo}"), "{err}");
    db.cleanup().await;
}

#[tokio::test]
async fn настройки_промокода_сохраняются_и_проверяются() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let ctx = context_with(store, Some(FakeSender::new()), None);
    let draft = rule_draft(Trigger::Lapsed, 365, Channel::Bot);
    let rule = create_rule(&ctx, &draft, None).await.unwrap();
    assert_eq!(rule.promo, Some(RulePromo::default()));
    let changed = RuleDraft {
        promo: Some(RulePromo {
            percent: 90,
            days: 1,
            repeat_days: 365,
            ..RulePromo::default()
        }),
        ..draft.clone()
    };
    let saved = update_rule(&ctx, rule.id, &changed, None).await.unwrap();
    assert_eq!(saved.promo, changed.promo);
    let off = update_rule(&ctx, rule.id, &plain_draft(Trigger::Lapsed, 30), None)
        .await
        .unwrap();
    assert_eq!(off.promo, None);
    let versions: i32 = {
        let mut conn = store.conn().await.unwrap();
        sqlx::query_scalar("SELECT version FROM auto_broadcasts WHERE id = $1")
            .bind(rule.id)
            .fetch_one(conn.conn())
            .await
            .unwrap()
    };
    assert_eq!(versions, 2);
    for promo in [
        RulePromo {
            percent: 0,
            ..RulePromo::default()
        },
        RulePromo {
            percent: 100,
            ..RulePromo::default()
        },
        RulePromo {
            days: 0,
            ..RulePromo::default()
        },
        RulePromo {
            days: 91,
            ..RulePromo::default()
        },
        RulePromo {
            repeat_days: 0,
            ..RulePromo::default()
        },
    ] {
        let wrong = RuleDraft {
            promo: Some(promo),
            ..draft.clone()
        };
        assert_eq!(
            code(create_rule(&ctx, &wrong, None).await.unwrap_err()),
            "broadcast.invalid"
        );
    }
    let long = RuleDraft {
        amount: 366,
        ..draft.clone()
    };
    assert_eq!(
        code(create_rule(&ctx, &long, None).await.unwrap_err()),
        "broadcast.invalid"
    );
    let hours = RuleDraft {
        amount: 5,
        unit: Unit::Hours,
        ..draft.clone()
    };
    assert_eq!(
        code(create_rule(&ctx, &hours, None).await.unwrap_err()),
        "broadcast.invalid"
    );
    let expired = RuleDraft {
        trigger: Trigger::Expired,
        amount: 91,
        ..draft.clone()
    };
    assert_eq!(
        code(create_rule(&ctx, &expired, None).await.unwrap_err()),
        "broadcast.invalid"
    );
    let heavy = RuleDraft {
        text: "я".repeat(4090),
        ..draft
    };
    let err = create_rule(&ctx, &heavy, None).await.unwrap_err();
    assert!(err.to_string().contains("промокод"), "{err}");
    let short = RuleDraft {
        promo: None,
        ..heavy
    };
    assert!(create_rule(&ctx, &short, None).await.is_ok());
    db.cleanup().await;
}

#[tokio::test]
async fn коды_из_рассылок_не_мешают_в_списке_промокодов() {
    let Some(db) = test_store().await else {
        return;
    };
    owner(&db).await;
    let store = &db.store;
    let sender = FakeSender::new();
    let ctx = context_with(store, Some(sender.clone()), None);
    let now = now_of(store).await;
    let client = tg_client(store, 8501).await;
    lapse(store, client, 30, now).await;
    create_rule(&ctx, &rule_draft(Trigger::Lapsed, 30, Channel::Bot), None)
        .await
        .unwrap();
    auto::check(&ctx, now).await.unwrap();
    send(&ctx, store, &sender).await;
    {
        let mut tx = store.begin().await.unwrap();
        promo::issue_personal(
            &mut tx,
            PromoKind::Percent { percent: 10 },
            None,
            "Приз",
            client,
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }
    let registry = Arc::new(ModuleRegistry::new(crate::catalog::all()).unwrap());
    let router = registry.admin_router(ctx.clone());
    let list = async |status: &str| -> Vec<String> {
        let answer = router
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/promo/codes?status={status}"))
                    .extension(admin(AdminRole::Admin))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(answer.status(), StatusCode::OK, "{status}");
        json_of(answer).await["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["code"].as_str().unwrap().to_string())
            .collect()
    };
    for status in ["all", "active"] {
        let codes = list(status).await;
        assert_eq!(codes.len(), 1, "{status}");
        assert!(codes[0].starts_with("WIN-"), "{status}");
    }
    assert!(list("disabled").await.is_empty());
    let mailed = list("auto").await;
    assert_eq!(mailed, vec![issued(store).await[0].code.clone()]);
    assert!(mailed[0].starts_with("SALE-"));
    db.cleanup().await;
}

#[tokio::test]
async fn свой_код_находится_при_оплате_без_ввода() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let sender = FakeSender::new();
    let ctx = context_with(store, Some(sender.clone()), None);
    let now = now_of(store).await;
    let own = tg_client(store, 7501).await;
    let other = tg_client(store, 7502).await;
    lapse(store, own, 30, now).await;
    create_rule(&ctx, &rule_draft(Trigger::Lapsed, 30, Channel::Bot), None)
        .await
        .unwrap();
    auto::check(&ctx, now).await.unwrap();
    let registry = Arc::new(ModuleRegistry::new(crate::catalog::all()).unwrap());
    let router = registry.client_router(ctx.clone());
    let mine = async |client: ClientId, query: &str| {
        let answer = router
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/promo/mine{query}"))
                    .extension(ClientPrincipal {
                        client_id: client,
                        channel: ClientChannel::Cabinet,
                        full_access: true,
                        session_id: Some(1),
                    })
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(answer.status(), StatusCode::OK);
        json_of(answer).await["found"].clone()
    };
    let nothing = serde_json::Value::Null;
    assert_eq!(mine(own, "").await, nothing);
    send(&ctx, store, &sender).await;
    let code = code_of(store, own).await;
    let found = serde_json::json!({
        "code": code.code,
        "label": format!("Промокод {}, −20%", code.code),
        "discount": true,
        "type": "percent",
        "percent": 20,
    });
    assert_eq!(mine(own, "").await, found);
    assert_eq!(mine(own, "?tariff_id=5").await, found);
    assert_eq!(mine(other, "").await, nothing);

    exec(
        store,
        "UPDATE promo_codes SET tariff_ids = '{5}' WHERE id = $1",
        code.id,
    )
    .await;
    assert_eq!(mine(own, "?tariff_id=5").await, found);
    assert_eq!(mine(own, "?tariff_id=6").await, nothing);
    exec(
        store,
        "UPDATE promo_codes SET active = false WHERE id = $1",
        code.id,
    )
    .await;
    assert_eq!(mine(own, "").await, nothing);
    exec(
        store,
        "UPDATE promo_codes SET active = true, valid_until = now() - interval '1 minute' WHERE id = $1",
        code.id,
    )
    .await;
    assert_eq!(mine(own, "").await, nothing);
    exec(
        store,
        "UPDATE promo_codes SET valid_until = NULL WHERE id = $1",
        code.id,
    )
    .await;
    assert_eq!(mine(own, "").await, found);
    {
        let mut tx = store.begin().await.unwrap();
        promo::issue_personal(
            &mut tx,
            PromoKind::Percent { percent: 50 },
            None,
            "Приз рулетки",
            other,
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }
    assert_eq!(mine(other, "").await, nothing);
    exec(
        store,
        "INSERT INTO promo_redemptions (promo_id, client_id, status) \
         SELECT id, owner_client_id, 'used' FROM promo_codes WHERE id = $1",
        code.id,
    )
    .await;
    assert_eq!(mine(own, "").await, nothing);
    let mut conn = store.conn().await.unwrap();
    let attempts: i64 = sqlx::query_scalar("SELECT count(*) FROM promo_attempts")
        .fetch_one(conn.conn())
        .await
        .unwrap();
    assert_eq!(attempts, 0);
    drop(conn);
    db.cleanup().await;
}
