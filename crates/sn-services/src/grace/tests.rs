use super::*;
use crate::checkout::testkit::*;
use crate::fulfillment::FulfillmentOutcome;
use crate::tariffs::ApplyReport;
use chrono::Duration as Days;
use serde_json::json;
use sn_domain::ids::{AdminId, ClientId};
use sn_domain::ledger::{LedgerKind, Wallet};
use sn_domain::money::{Currency, Money};
use sn_domain::order::Order;
use sn_domain::plan::whole_seconds;
use sn_domain::settings::{AutoRenewSettings, MultiSubscriptions, keys};
use sn_domain::tariff::Tariff;
use sn_modules::{BalanceChange, CoreApi, Lifted, Restricted, TrafficRestriction};
use sn_remnawave::fake::Fault;
use sn_remnawave::{InternalSquad, SquadInfo, SquadRef};
use uuid::Uuid;

type GraceRow = (String, DateTime<Utc>, DateTime<Utc>, Option<i64>);

pub(crate) async fn set_grace(kit: &Kit, days: u32) {
    let mut settings = kit.services.settings().autorenew;
    settings.grace_days = days;
    save_autorenew(kit, settings).await;
}

async fn set_grace_squad(kit: &Kit, squad: Option<u128>) {
    let mut settings = kit.services.settings().autorenew;
    settings.grace_squad = squad.map(self::squad);
    save_autorenew(kit, settings).await;
}

async fn save_autorenew(kit: &Kit, settings: AutoRenewSettings) {
    {
        let mut conn = kit.services.store().conn().await.unwrap();
        conn.settings()
            .set(
                keys::AUTORENEW,
                &serde_json::to_value(settings).unwrap(),
                None,
            )
            .await
            .unwrap();
    }
    kit.services.reload().await.unwrap();
    kit.services.set_remna(Some(kit.remna.clone()));
}

pub(crate) async fn lapsed(
    kit: &Kit,
    tariff: &Tariff,
    telegram_id: i64,
) -> (ClientId, Subscription) {
    let client_id = client(&kit.services, telegram_id).await;
    let provisioned = provision(kit, client_id, tariff, 90).await;
    let subscription = expire_in(
        kit,
        &provisioned,
        moment(Days::minutes(-5)),
        SubscriptionStatus::Expired,
    )
    .await;
    (client_id, subscription)
}

pub(crate) async fn rows(kit: &Kit, id: SubscriptionId) -> Vec<GraceRow> {
    sqlx::query_as(
        "SELECT status, expired_at, grace_until, order_id FROM subscription_grace \
         WHERE subscription_id = $1 ORDER BY id",
    )
    .bind(id.0)
    .fetch_all(kit.services.store().pool())
    .await
    .unwrap()
}

async fn grace_notices(kit: &Kit) -> Vec<(ClientId, serde_json::Value)> {
    jobs(&kit.services)
        .await
        .into_iter()
        .filter_map(|job| match job {
            JobPayload::Notify {
                client_id,
                template,
                params,
            } if template == TEMPLATE => Some((client_id, params)),
            _ => None,
        })
        .collect()
}

async fn stored(kit: &Kit, id: SubscriptionId) -> Subscription {
    let mut conn = kit.services.store().conn().await.unwrap();
    conn.subscriptions().get(id).await.unwrap()
}

async fn drain(kit: &Kit, client_id: ClientId) {
    let current = balance(&kit.services, client_id).await;
    kit.services
        .change_balance(BalanceChange {
            client_id,
            wallet: Wallet::Main,
            amount: Money::new(-current, Currency::Usd),
            kind: LedgerKind::Purchase,
            comment: None,
            idempotency_key: format!("drain:{}", Uuid::new_v4()),
            order_id: None,
            payment_id: None,
        })
        .await
        .unwrap();
}

async fn shift_back(kit: &Kit, subscription: &Subscription, by: Days) -> Subscription {
    sqlx::query(
        "UPDATE subscription_grace SET expired_at = expired_at - $2, grace_until = grace_until - $2 \
         WHERE subscription_id = $1",
    )
    .bind(subscription.id.0)
    .bind(by)
    .execute(kit.services.store().pool())
    .await
    .unwrap();
    let until = remna_user(kit, subscription).await.expire_at - by;
    let status = if until <= Utc::now() {
        SubscriptionStatus::Expired
    } else {
        SubscriptionStatus::Active
    };
    expire_in(kit, subscription, until, status).await
}

async fn fulfil(kit: &Kit, order: &Order) -> Order {
    let outcome = kit.services.fulfillment().run(order.id).await.unwrap();
    assert!(
        matches!(outcome, FulfillmentOutcome::Done { .. }),
        "{outcome:?}"
    );
    self::order(&kit.services, order.id).await
}

fn at(value: &serde_json::Value) -> DateTime<Utc> {
    serde_json::from_value(value.clone()).unwrap()
}

#[tokio::test]
async fn отсрочка_выдаётся_один_раз_за_окончание_и_пишет_клиенту() {
    let Some(kit) = kit().await else { return };
    set_grace(&kit, 2).await;
    let tariff = standard(&kit.services).await;
    let (client_id, subscription) = lapsed(&kit, &tariff, 9_501).await;
    let ended = subscription.mirror.expire_at.unwrap();
    let until = ended + Days::days(2);
    drain(&kit, client_id).await;
    jobs(&kit.services).await;
    let now = kit.services.now();
    let report = kit.services.autorenew().run_due(now).await.unwrap();
    assert_eq!(report.graced, 1);
    let user = remna_user(&kit, &subscription).await;
    assert_eq!(user.expire_at, until);
    assert_eq!(user.status, sn_remnawave::UserStatus::Active);
    let current = stored(&kit, subscription.id).await;
    assert_eq!(current.mirror.expire_at, Some(until));
    assert_eq!(current.mirror.status, Some(SubscriptionStatus::Active));
    assert_eq!(
        rows(&kit, subscription.id).await,
        vec![("granted".into(), ended, until, None)]
    );
    let sent = grace_notices(&kit).await;
    assert_eq!(sent.len(), 1, "клиенту уходит сообщение об отсрочке");
    assert_eq!(sent[0].0, client_id);
    assert_eq!(sent[0].1["subscription_id"], json!(subscription.id));
    assert_eq!(at(&sent[0].1["expire_at"]), until);
    assert_eq!(at(&sent[0].1["original_expire_at"]), ended);
    let audit = {
        let mut conn = kit.services.store().conn().await.unwrap();
        conn.audit()
            .for_entity(audit_entity::SUBSCRIPTION, subscription.id.0, 20)
            .await
            .unwrap()
    };
    let grants: Vec<_> = audit.iter().filter(|r| r.action == AUDIT).collect();
    assert_eq!(grants.len(), 1);
    assert_eq!(grants[0].details["days"], json!(2));
    assert_eq!(grants[0].actor_kind, "system");
    let view = kit
        .services
        .subscriptions()
        .view(subscription.id, crate::Actor::Client(client_id), false)
        .await
        .unwrap();
    assert_eq!(
        view.grace,
        Some(GraceView {
            ended_at: ended,
            until,
            days: 2,
            limited: false,
            traffic: None,
        })
    );
    let listed = kit
        .services
        .subscriptions()
        .list_for_client(client_id)
        .await
        .unwrap();
    assert_eq!(listed[0].grace, view.grace);
    let updates = kit.remna.calls_of("update_user").len();

    let autorenew = kit.services.autorenew();
    assert_eq!(autorenew.run_due(now).await.unwrap().graced, 0);
    assert_eq!(
        autorenew.grant_grace(now + Days::hours(6)).await.unwrap(),
        0
    );
    assert_eq!(
        autorenew
            .grant_grace(until + Days::minutes(5))
            .await
            .unwrap(),
        0,
        "конец отсрочки — не новое окончание"
    );
    assert_eq!(remna_user(&kit, &subscription).await.expire_at, until);
    assert!(grace_notices(&kit).await.is_empty());
    assert_eq!(kit.remna.calls_of("update_user").len(), updates);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn сбой_remnawave_или_панели_не_даёт_отсрочку_дважды() {
    let Some(kit) = kit().await else { return };
    set_grace(&kit, 3).await;
    let tariff = standard(&kit.services).await;
    let autorenew = kit.services.autorenew();
    let now = kit.services.now();

    let (_, refused) = lapsed(&kit, &tariff, 9_502).await;
    let refused_end = refused.mirror.expire_at.unwrap();
    jobs(&kit.services).await;
    kit.remna.fail_on("update_user", Fault::Unavailable);
    assert_eq!(autorenew.grant_grace(now).await.unwrap(), 0);
    assert_eq!(
        rows(&kit, refused.id).await,
        vec![(
            "pending".into(),
            refused_end,
            refused_end + Days::days(3),
            None
        )]
    );
    assert_eq!(remna_user(&kit, &refused).await.expire_at, refused_end);
    assert!(grace_notices(&kit).await.is_empty());
    assert_eq!(autorenew.grant_grace(now).await.unwrap(), 1);
    assert_eq!(
        remna_user(&kit, &refused).await.expire_at,
        refused_end + Days::days(3)
    );
    assert_eq!(rows(&kit, refused.id).await[0].0, "granted");
    assert_eq!(grace_notices(&kit).await.len(), 1);

    let (_, lost) = lapsed(&kit, &tariff, 9_503).await;
    let lost_end = lost.mirror.expire_at.unwrap();
    kit.remna.fail_on("update_user", Fault::TimeoutAfterApply);
    assert_eq!(autorenew.grant_grace(now).await.unwrap(), 1);
    assert_eq!(
        remna_user(&kit, &lost).await.expire_at,
        lost_end + Days::days(3)
    );
    assert_eq!(rows(&kit, lost.id).await[0].0, "granted");
    assert_eq!(grace_notices(&kit).await.len(), 1);

    let (_, crashed) = lapsed(&kit, &tariff, 9_504).await;
    let crashed_end = crashed.mirror.expire_at.unwrap();
    sqlx::query(
        "INSERT INTO subscription_grace (subscription_id, expired_at, grace_until, days) \
         VALUES ($1, $2, $3, 3)",
    )
    .bind(crashed.id.0)
    .bind(crashed_end)
    .bind(crashed_end + Days::days(3))
    .execute(kit.services.store().pool())
    .await
    .unwrap();
    expire_in(
        &kit,
        &crashed,
        crashed_end + Days::days(3),
        SubscriptionStatus::Active,
    )
    .await;
    let updates = kit.remna.calls_of("update_user").len();
    assert_eq!(autorenew.grant_grace(now).await.unwrap(), 1);
    assert_eq!(kit.remna.calls_of("update_user").len(), updates);
    assert_eq!(
        remna_user(&kit, &crashed).await.expire_at,
        crashed_end + Days::days(3)
    );
    assert_eq!(rows(&kit, crashed.id).await[0].0, "granted");
    assert_eq!(grace_notices(&kit).await.len(), 1);

    assert_eq!(autorenew.grant_grace(now).await.unwrap(), 0);
    for subscription in [&refused, &lost, &crashed] {
        assert_eq!(rows(&kit, subscription.id).await.len(), 1);
    }
    assert!(grace_notices(&kit).await.is_empty());
    kit.db.cleanup().await;
}

#[tokio::test]
async fn отсрочки_нет_без_настройки_и_у_давних_пробных_заблокированных_выключенных_и_оплаченных() {
    let Some(kit) = kit().await else { return };
    let tariff = standard(&kit.services).await;
    let autorenew = kit.services.autorenew();
    let now = kit.services.now();
    let (_, plain) = lapsed(&kit, &tariff, 9_511).await;
    assert_eq!(
        autorenew.grant_grace(now).await.unwrap(),
        0,
        "по умолчанию отсрочки нет"
    );
    assert!(rows(&kit, plain.id).await.is_empty());
    set_grace(&kit, 2).await;

    let old_client = client(&kit.services, 9_512).await;
    let old = provision(&kit, old_client, &tariff, 90).await;
    let old = expire_in(
        &kit,
        &old,
        moment(-Days::hours(13)),
        SubscriptionStatus::Expired,
    )
    .await;
    let (_, trial) = lapsed(&kit, &tariff, 9_513).await;
    sqlx::query("UPDATE subscriptions SET kind = 'trial' WHERE id = $1")
        .bind(trial.id.0)
        .execute(kit.services.store().pool())
        .await
        .unwrap();
    let (blocked_client, blocked) = lapsed(&kit, &tariff, 9_514).await;
    sqlx::query("UPDATE clients SET status = 'blocked' WHERE id = $1")
        .bind(blocked_client.0)
        .execute(kit.services.store().pool())
        .await
        .unwrap();
    let disabled_client = client(&kit.services, 9_515).await;
    let disabled = provision(&kit, disabled_client, &tariff, 90).await;
    let disabled = expire_in(
        &kit,
        &disabled,
        moment(Days::minutes(-5)),
        SubscriptionStatus::Disabled,
    )
    .await;
    let (paying_client, paying) = lapsed(&kit, &tariff, 9_516).await;
    credit(&kit.services, paying_client, 10_000).await;
    let unpaid = buy_with_balance(
        &kit.services,
        paying_client,
        cart(&tariff, 30, Some(&paying)),
    )
    .await;
    assert_eq!(unpaid.status, sn_domain::order::OrderStatus::Paid);
    let (_, renewed) = lapsed(&kit, &tariff, 9_517).await;
    let later = moment(Days::days(30));
    let mut user = remna_user(&kit, &renewed).await;
    user.expire_at = later;
    user.status = sn_remnawave::UserStatus::Active;
    user.updated_at = Utc::now();
    kit.remna.insert_user(user);

    assert_eq!(autorenew.grant_grace(now).await.unwrap(), 1);
    assert_eq!(rows(&kit, plain.id).await.len(), 1);
    assert_eq!(
        stored(&kit, renewed.id).await.mirror.expire_at,
        Some(later),
        "устаревшее зеркало обновлено из Remnawave"
    );
    for subscription in [&old, &trial, &blocked, &disabled, &paying, &renewed] {
        assert!(
            rows(&kit, subscription.id).await.is_empty(),
            "подписка {}",
            subscription.id
        );
    }
    let paid = fulfil(&kit, &unpaid).await;
    assert_eq!(paid.status, sn_domain::order::OrderStatus::Fulfilled);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn продление_в_отсрочке_и_после_неё_не_даёт_бесплатных_дней() {
    let Some(kit) = kit().await else { return };
    set_grace(&kit, 2).await;
    let tariff = standard(&kit.services).await;
    let autorenew = kit.services.autorenew();
    let (client_id, subscription) = lapsed(&kit, &tariff, 9_521).await;
    let ended = subscription.mirror.expire_at.unwrap();
    assert_eq!(autorenew.grant_grace(kit.services.now()).await.unwrap(), 1);
    credit(&kit.services, client_id, 100_000).await;
    let quote = kit
        .services
        .checkout()
        .quote(client_id, &cart(&tariff, 30, Some(&subscription)))
        .await
        .unwrap();
    assert_eq!(quote.expire_preview, ended + Days::days(30));
    let order = buy_with_balance(
        &kit.services,
        client_id,
        cart(&tariff, 30, Some(&subscription)),
    )
    .await;
    let order = fulfil(&kit, &order).await;
    assert_eq!(
        remna_user(&kit, &subscription).await.expire_at,
        ended + Days::days(30),
        "продление в отсрочке считается от исходного окончания"
    );
    assert_eq!(
        rows(&kit, subscription.id).await,
        vec![(
            "settled".into(),
            ended,
            ended + Days::days(2),
            Some(order.id.0)
        )]
    );
    let next = buy_with_balance(
        &kit.services,
        client_id,
        cart(&tariff, 30, Some(&subscription)),
    )
    .await;
    fulfil(&kit, &next).await;
    assert_eq!(
        remna_user(&kit, &subscription).await.expire_at,
        ended + Days::days(60),
        "отсрочка вычитается один раз"
    );
    let view = kit
        .services
        .subscriptions()
        .view(subscription.id, crate::Actor::Client(client_id), false)
        .await
        .unwrap();
    assert_eq!(view.grace, None, "погашенная отсрочка не показывается");

    let (late_client, late) = lapsed(&kit, &tariff, 9_522).await;
    assert_eq!(autorenew.grant_grace(kit.services.now()).await.unwrap(), 1);
    let late = shift_back(&kit, &late, Days::days(3)).await;
    assert!(late.mirror.expire_at.unwrap() < kit.services.now());
    credit(&kit.services, late_client, 100_000).await;
    let quote = kit
        .services
        .checkout()
        .quote(late_client, &cart(&tariff, 30, Some(&late)))
        .await
        .unwrap();
    let preview_from = whole_seconds(kit.services.now() + Days::days(28));
    assert!(
        (quote.expire_preview - preview_from).num_seconds().abs() <= 5,
        "{} против {preview_from}",
        quote.expire_preview
    );
    let order = buy_with_balance(&kit.services, late_client, cart(&tariff, 30, Some(&late))).await;
    let order = fulfil(&kit, &order).await;
    assert_eq!(
        remna_user(&kit, &late).await.expire_at,
        whole_seconds(order.paid_at.unwrap() + Days::days(28)),
        "оплата после отсрочки: дни отсрочки вычитаются из нового срока"
    );
    assert_eq!(rows(&kit, late.id).await[0].0, "settled");
    kit.db.cleanup().await;
}

#[tokio::test]
async fn попытки_списания_идут_по_исходной_дате_окончания() {
    let Some(kit) = kit().await else { return };
    set_grace(&kit, 5).await;
    let tariff = standard(&kit.services).await;
    let autorenew = kit.services.autorenew();
    let now = kit.services.now();
    let (client_id, subscription) = lapsed(&kit, &tariff, 9_531).await;
    let ended = subscription.mirror.expire_at.unwrap();
    let cycle = |at: DateTime<Utc>| at.format("%Y-%m-%dT%H:%M:%SZ").to_string();
    let attempts = |key: String| {
        let kit = &kit;
        async move {
            let mut conn = kit.services.store().conn().await.unwrap();
            conn.autorenew()
                .attempts(subscription.id, &key)
                .await
                .unwrap()
        }
    };
    drain(&kit, client_id).await;
    jobs(&kit.services).await;

    let reminders = || {
        let kit = &kit;
        async move {
            crate::autorenew::tests::notifications(&jobs(&kit.services).await, "autorenew.reminder")
        }
    };

    let before = autorenew.run_due(now - Days::hours(1)).await.unwrap();
    assert_eq!((before.graced, before.reminded), (0, 1));
    assert_eq!(attempts(cycle(ended)).await, 1);
    assert_eq!(reminders().await, 1);

    let first = autorenew.run_due(now).await.unwrap();
    assert_eq!(first.graced, 1);
    assert_eq!(first.reminded, 0, "напоминание по этому сроку уже было");
    assert_eq!(attempts(cycle(ended)).await, 2);
    assert_eq!(attempts(cycle(ended + Days::days(5))).await, 0);
    assert_eq!(reminders().await, 0);

    let second = autorenew.run_due(now + Days::days(1)).await.unwrap();
    assert_eq!(second.due, 1);
    assert_eq!(attempts(cycle(ended)).await, 3);
    assert_eq!(reminders().await, 0);

    credit(&kit.services, client_id, 100_000).await;
    let charged = autorenew.run_due(now + Days::days(2)).await.unwrap();
    assert_eq!(charged.charged, 1);
    assert_eq!(attempts(cycle(ended)).await, 4);
    let renewals = crate::autorenew::tests::renewals(&kit, &subscription).await;
    assert_eq!(renewals.len(), 1);
    fulfil(&kit, &renewals[0].0).await;
    assert_eq!(
        remna_user(&kit, &subscription).await.expire_at,
        ended + Days::days(90),
        "автопродление в отсрочке не даёт бесплатных дней"
    );
    assert_eq!(rows(&kit, subscription.id).await[0].0, "settled");

    let (other_client, other) = lapsed(&kit, &tariff, 9_532).await;
    drain(&kit, other_client).await;
    assert_eq!(autorenew.run_due(now).await.unwrap().graced, 1);
    jobs(&kit.services).await;
    autorenew.run_due(now + Days::days(4)).await.unwrap();
    let current = stored(&kit, other.id).await;
    assert!(
        !current.autorenew.enabled,
        "автопродление выключается через retry_days после исходного окончания, а не после отсрочки"
    );
    assert_eq!(
        current.mirror.expire_at,
        Some(other.mirror.expire_at.unwrap() + Days::days(5))
    );
    assert_eq!(
        crate::autorenew::tests::notifications(&jobs(&kit.services).await, "autorenew.disabled"),
        1
    );
    kit.db.cleanup().await;
}

#[tokio::test]
async fn завершение_давно_истёкшей_подписки_закрывает_отсрочку() {
    let Some(kit) = kit().await else { return };
    let client_id = client(&kit.services, 9_541).await;
    let mut conn = kit.services.store().conn().await.unwrap();
    let identities: Vec<_> = conn
        .clients()
        .identities(client_id)
        .await
        .unwrap()
        .into_iter()
        .map(|i| (i.kind, i.value))
        .collect();
    assert!(conn.trials().claim(client_id, &identities).await.unwrap());
    drop(conn);
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO subscriptions (client_id, kind, status, expire_at, autorenew_enabled) \
         VALUES ($1, 'paid', 'expired', now() - interval '120 days', true) RETURNING id",
    )
    .bind(client_id.0)
    .fetch_one(kit.services.store().pool())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO subscription_grace (subscription_id, expired_at, grace_until, days, status, granted_at) \
         VALUES ($1, now() - interval '123 days', now() - interval '120 days', 3, 'granted', now() - interval '123 days')",
    )
    .bind(id)
    .execute(kit.services.store().pool())
    .await
    .unwrap();
    assert_eq!(
        kit.services
            .autorenew()
            .end_expired(kit.services.now())
            .await
            .unwrap()
            .ended,
        1
    );
    let statuses: Vec<String> =
        sqlx::query_scalar("SELECT status FROM subscription_grace WHERE subscription_id = $1")
            .bind(id)
            .fetch_all(kit.services.store().pool())
            .await
            .unwrap();
    assert_eq!(statuses, ["closed"]);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn отсрочка_одной_подписки_не_трогает_другие_подписки_клиента() {
    let Some(kit) = kit().await else { return };
    {
        let mut conn = kit.services.store().conn().await.unwrap();
        conn.settings()
            .set_as(
                keys::MULTI_SUBSCRIPTIONS,
                &MultiSubscriptions {
                    enabled: true,
                    ..Default::default()
                },
                None,
            )
            .await
            .unwrap();
    }
    set_grace(&kit, 3).await;
    let tariff = standard(&kit.services).await;
    let client_id = client(&kit.services, 9_551).await;
    let first = provision(&kit, client_id, &tariff, 90).await;
    let second = provision(&kit, client_id, &tariff, 90).await;
    assert_ne!(first.id, second.id);
    let second_end = second.mirror.expire_at.unwrap();
    let first = expire_in(
        &kit,
        &first,
        moment(Days::minutes(-5)),
        SubscriptionStatus::Expired,
    )
    .await;
    let ended = first.mirror.expire_at.unwrap();
    assert_eq!(
        kit.services
            .autorenew()
            .grant_grace(kit.services.now())
            .await
            .unwrap(),
        1
    );
    assert_eq!(rows(&kit, first.id).await.len(), 1);
    assert!(rows(&kit, second.id).await.is_empty());
    credit(&kit.services, client_id, 100_000).await;
    let other = buy_with_balance(&kit.services, client_id, cart(&tariff, 30, Some(&second))).await;
    fulfil(&kit, &other).await;
    assert_eq!(
        remna_user(&kit, &second).await.expire_at,
        second_end + Days::days(30)
    );
    assert_eq!(rows(&kit, first.id).await[0].0, "granted");
    let own = buy_with_balance(&kit.services, client_id, cart(&tariff, 30, Some(&first))).await;
    fulfil(&kit, &own).await;
    assert_eq!(
        remna_user(&kit, &first).await.expire_at,
        ended + Days::days(30)
    );
    assert_eq!(rows(&kit, first.id).await[0].0, "settled");
    kit.db.cleanup().await;
}

#[tokio::test]
async fn оплата_до_завершения_выдачи_отсрочки_учитывает_только_выданные_дни() {
    let Some(kit) = kit().await else { return };
    set_grace(&kit, 3).await;
    let tariff = standard(&kit.services).await;
    let pending = |subscription: &Subscription| {
        let kit = &kit;
        let id = subscription.id;
        let ended = subscription.mirror.expire_at.unwrap();
        async move {
            sqlx::query(
                "INSERT INTO subscription_grace (subscription_id, expired_at, grace_until, days) \
                 VALUES ($1, $2, $3, 3)",
            )
            .bind(id.0)
            .bind(ended)
            .bind(ended + Days::days(3))
            .execute(kit.services.store().pool())
            .await
            .unwrap();
        }
    };

    let (client_id, applied) = lapsed(&kit, &tariff, 9_561).await;
    let ended = applied.mirror.expire_at.unwrap();
    pending(&applied).await;
    expire_in(
        &kit,
        &applied,
        ended + Days::days(3),
        SubscriptionStatus::Active,
    )
    .await;
    credit(&kit.services, client_id, 100_000).await;
    let order = buy_with_balance(&kit.services, client_id, cart(&tariff, 30, Some(&applied))).await;
    let order = fulfil(&kit, &order).await;
    assert_eq!(
        remna_user(&kit, &applied).await.expire_at,
        ended + Days::days(30),
        "дни отсрочки уже в Remnawave, значит, вычитаются"
    );
    assert_eq!(
        rows(&kit, applied.id).await,
        vec![(
            "settled".into(),
            ended,
            ended + Days::days(3),
            Some(order.id.0)
        )]
    );

    let (other_client, untouched) = lapsed(&kit, &tariff, 9_562).await;
    pending(&untouched).await;
    credit(&kit.services, other_client, 100_000).await;
    let order = buy_with_balance(
        &kit.services,
        other_client,
        cart(&tariff, 30, Some(&untouched)),
    )
    .await;
    let order = fulfil(&kit, &order).await;
    assert_eq!(
        remna_user(&kit, &untouched).await.expire_at,
        whole_seconds(order.paid_at.unwrap() + Days::days(30)),
        "отсрочку не успели выдать, вычитать нечего"
    );
    assert_eq!(rows(&kit, untouched.id).await[0].0, "settled");

    jobs(&kit.services).await;
    assert_eq!(
        kit.services
            .autorenew()
            .grant_grace(kit.services.now())
            .await
            .unwrap(),
        0
    );
    assert!(grace_notices(&kit).await.is_empty());
    kit.db.cleanup().await;
}

const GRACE_SQUAD: u128 = 3;
const EXTRA: u128 = 4;
const SLOW: u128 = 5;

fn internal(numbers: &[u128]) -> Vec<InternalSquad> {
    numbers
        .iter()
        .map(|n| InternalSquad {
            uuid: Uuid::from_u128(*n),
            name: format!("Сквад {n}"),
            view_position: 0,
            info: SquadInfo::default(),
            inbounds: Vec::new(),
        })
        .collect()
}

fn uuids(numbers: &[u128]) -> Vec<Uuid> {
    numbers.iter().map(|n| Uuid::from_u128(*n)).collect()
}

fn set_of(numbers: &[u128]) -> HashSet<Uuid> {
    uuids(numbers).into_iter().collect()
}

async fn limited_setup(kit: &Kit, days: u32) {
    kit.remna
        .set_squads(internal(&[1, 2, GRACE_SQUAD, EXTRA, SLOW, 9]));
    set_grace(kit, days).await;
    set_grace_squad(kit, Some(GRACE_SQUAD)).await;
}

async fn user_squads(kit: &Kit, subscription: &Subscription) -> HashSet<Uuid> {
    squads_of(&remna_user(kit, subscription).await)
        .into_iter()
        .collect()
}

async fn set_user_squads(kit: &Kit, subscription: &Subscription, numbers: &[u128]) {
    set_user(kit, subscription, |user| {
        user.active_internal_squads = numbers
            .iter()
            .map(|n| SquadRef {
                uuid: Uuid::from_u128(*n),
                name: format!("Сквад {n}"),
            })
            .collect();
    })
    .await;
}

struct Swap {
    squad: Option<Uuid>,
    held: HashSet<Uuid>,
    restored: bool,
}

async fn move_squads(kit: &Kit, tariff: &Tariff, numbers: &[u128]) -> (Tariff, ApplyReport) {
    let mut form = tariff.clone();
    form.squads = numbers.iter().map(|n| squad(*n)).collect();
    let input = serde_json::from_value(serde_json::to_value(&form).unwrap()).unwrap();
    let (saved, report) = kit
        .services
        .tariffs()
        .update_and_apply(tariff.id, &input, AdminId(1), true)
        .await
        .unwrap();
    (saved, report.unwrap())
}

async fn swap(kit: &Kit, id: SubscriptionId) -> Swap {
    let (squad, held, restored): (Option<Uuid>, Option<Vec<Uuid>>, bool) = sqlx::query_as(
        "SELECT squad, held_squads, restored_at IS NOT NULL FROM subscription_grace \
         WHERE subscription_id = $1 ORDER BY id DESC LIMIT 1",
    )
    .bind(id.0)
    .fetch_one(kit.services.store().pool())
    .await
    .unwrap();
    Swap {
        squad,
        held: held.unwrap_or_default().into_iter().collect(),
        restored,
    }
}

async fn notices_of(kit: &Kit, wanted: &str) -> Vec<(ClientId, serde_json::Value)> {
    jobs(&kit.services)
        .await
        .into_iter()
        .filter_map(|job| match job {
            JobPayload::Notify {
                client_id,
                template,
                params,
            } if template == wanted => Some((client_id, params)),
            _ => None,
        })
        .collect()
}

async fn restorations(kit: &Kit, id: SubscriptionId) -> usize {
    let mut conn = kit.services.store().conn().await.unwrap();
    conn.audit()
        .for_entity(audit_entity::SUBSCRIPTION, id.0, 50)
        .await
        .unwrap()
        .iter()
        .filter(|r| r.action == AUDIT_RESTORED)
        .count()
}

#[tokio::test]
async fn на_время_отсрочки_остаются_telegram_и_оплата_а_после_неё_прежние_сквады() {
    let Some(kit) = kit().await else { return };
    limited_setup(&kit, 2).await;
    let tariff = standard(&kit.services).await;
    let (client_id, subscription) = lapsed(&kit, &tariff, 9_571).await;
    set_user_squads(&kit, &subscription, &[1, 2, EXTRA]).await;
    let ended = subscription.mirror.expire_at.unwrap();
    let until = ended + Days::days(2);
    drain(&kit, client_id).await;
    jobs(&kit.services).await;
    let now = kit.services.now();
    let drops = kit.remna.calls_of("drop_connections").len();
    assert_eq!(
        kit.services.autorenew().run_due(now).await.unwrap().graced,
        1
    );
    let user = remna_user(&kit, &subscription).await;
    assert_eq!(user.expire_at, until);
    assert_eq!(user.status, sn_remnawave::UserStatus::Active);
    assert_eq!(
        user_squads(&kit, &subscription).await,
        set_of(&[GRACE_SQUAD])
    );
    assert_eq!(
        kit.remna.calls_of("drop_connections").len(),
        drops + 1,
        "старые подключения сброшены"
    );
    let row = swap(&kit, subscription.id).await;
    assert_eq!(row.squad, Some(Uuid::from_u128(GRACE_SQUAD)));
    assert_eq!(row.held, set_of(&[1, 2, EXTRA]));
    assert!(!row.restored);
    let sent = notices_of(&kit, TEMPLATE_LIMITED).await;
    assert_eq!(sent.len(), 1, "клиенту уходит отдельный текст");
    assert_eq!(sent[0].0, client_id);
    assert_eq!(sent[0].1["subscription_id"], json!(subscription.id));
    assert_eq!(at(&sent[0].1["expire_at"]), until);
    let view = kit
        .services
        .subscriptions()
        .view(subscription.id, crate::Actor::Client(client_id), false)
        .await
        .unwrap();
    assert_eq!(
        view.grace,
        Some(GraceView {
            ended_at: ended,
            until,
            days: 2,
            limited: true,
            traffic: None,
        })
    );

    let secret = "0123456789abcdef0123456789abcdef";
    kit.services.set_remna_webhook_secret(Some(secret.into()));
    let body = sn_remnawave::fake::user_webhook(
        "user.modified",
        &remna_user(&kit, &subscription).await,
        Utc::now(),
    );
    let sync = kit.services.remna_sync();
    let crate::remna_sync::RemnaWebhookResult::Accepted { event_id } = sync
        .accept_webhook(Some(&sn_remnawave::webhook::sign(secret, &body)), &body)
        .await
        .unwrap()
    else {
        panic!("вебхук не принят");
    };
    sync.process_event(event_id).await.unwrap();
    sync.refresh_subscription(subscription.id).await.unwrap();
    sync.reconcile(100).await.unwrap();
    let autorenew = kit.services.autorenew();
    assert_eq!(
        autorenew.grant_grace(now + Days::hours(1)).await.unwrap(),
        0
    );
    assert_eq!(
        user_squads(&kit, &subscription).await,
        set_of(&[GRACE_SQUAD]),
        "вебхуки и сверка не возвращают сквады раньше времени"
    );
    let row = swap(&kit, subscription.id).await;
    assert_eq!(row.held, set_of(&[1, 2, EXTRA]), "и не теряют прежние");
    assert!(!row.restored);

    kit.remna.fail_on("update_user", Fault::TimeoutAfterApply);
    assert_eq!(
        autorenew
            .grant_grace(until + Days::minutes(5))
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        user_squads(&kit, &subscription).await,
        set_of(&[1, 2, EXTRA])
    );
    assert!(swap(&kit, subscription.id).await.restored);
    assert_eq!(restorations(&kit, subscription.id).await, 1);
    let updates = kit.remna.calls_of("update_user").len();
    assert_eq!(
        autorenew
            .grant_grace(until + Days::minutes(10))
            .await
            .unwrap(),
        0
    );
    assert_eq!(kit.remna.calls_of("update_user").len(), updates);
    let view = kit
        .services
        .subscriptions()
        .view(subscription.id, crate::Actor::Client(client_id), false)
        .await
        .unwrap();
    assert_eq!(view.grace.map(|g| g.limited), Some(false));
    kit.db.cleanup().await;
}

#[tokio::test]
async fn оплата_в_отсрочке_возвращает_сквады_а_новое_окончание_снова_ограничивает() {
    let Some(kit) = kit().await else { return };
    limited_setup(&kit, 3).await;
    let tariff = standard(&kit.services).await;
    let (client_id, subscription) = lapsed(&kit, &tariff, 9_572).await;
    set_user_squads(&kit, &subscription, &[1, 2, EXTRA]).await;
    let ended = subscription.mirror.expire_at.unwrap();
    let autorenew = kit.services.autorenew();
    assert_eq!(autorenew.grant_grace(kit.services.now()).await.unwrap(), 1);
    assert_eq!(
        user_squads(&kit, &subscription).await,
        set_of(&[GRACE_SQUAD])
    );
    credit(&kit.services, client_id, 100_000).await;
    let order = buy_with_balance(
        &kit.services,
        client_id,
        cart(&tariff, 30, Some(&subscription)),
    )
    .await;
    fulfil(&kit, &order).await;
    assert_eq!(
        remna_user(&kit, &subscription).await.expire_at,
        ended + Days::days(30)
    );
    assert_eq!(
        user_squads(&kit, &subscription).await,
        set_of(&[1, 2, EXTRA]),
        "после оплаты сквады тарифа и прежние, без сквада отсрочки"
    );
    assert_eq!(rows(&kit, subscription.id).await[0].0, "settled");
    let updates = kit.remna.calls_of("update_user").len();
    assert_eq!(autorenew.grant_grace(kit.services.now()).await.unwrap(), 0);
    assert!(swap(&kit, subscription.id).await.restored);
    assert_eq!(
        kit.remna.calls_of("update_user").len(),
        updates,
        "сквады уже вернула оплата"
    );
    assert_eq!(restorations(&kit, subscription.id).await, 0);

    let again = expire_in(
        &kit,
        &stored(&kit, subscription.id).await,
        moment(Days::minutes(-3)),
        SubscriptionStatus::Expired,
    )
    .await;
    let second = again.mirror.expire_at.unwrap();
    assert_ne!(second, ended);
    assert_eq!(autorenew.grant_grace(kit.services.now()).await.unwrap(), 1);
    assert_eq!(rows(&kit, subscription.id).await.len(), 2);
    assert_eq!(
        user_squads(&kit, &subscription).await,
        set_of(&[GRACE_SQUAD])
    );
    assert_eq!(
        swap(&kit, subscription.id).await.held,
        set_of(&[1, 2, EXTRA])
    );
    assert_eq!(
        autorenew
            .grant_grace(second + Days::days(3) + Days::minutes(1))
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        user_squads(&kit, &subscription).await,
        set_of(&[1, 2, EXTRA])
    );
    assert_eq!(restorations(&kit, subscription.id).await, 1);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn смена_сквадов_тарифа_и_лимит_трафика_в_отсрочке_не_теряют_прежние_сквады() {
    let Some(kit) = kit().await else { return };
    limited_setup(&kit, 2).await;
    let tariff = standard(&kit.services).await;
    let (_, subscription) = lapsed(&kit, &tariff, 9_573).await;
    let (_, slowed) = lapsed(&kit, &tariff, 9_574).await;
    set_user_squads(&kit, &slowed, &[SLOW]).await;
    let autorenew = kit.services.autorenew();
    assert_eq!(autorenew.grant_grace(kit.services.now()).await.unwrap(), 2);
    assert_eq!(user_squads(&kit, &slowed).await, set_of(&[GRACE_SQUAD]));
    assert_eq!(swap(&kit, slowed.id).await.held, set_of(&[SLOW]));

    let lifted = kit
        .services
        .subscriptions()
        .lift_traffic(
            slowed.id,
            &TrafficRestriction::Squad {
                squad: Uuid::from_u128(SLOW),
                previous: uuids(&[1, 2]),
            },
        )
        .await
        .unwrap();
    assert!(matches!(lifted, Lifted::Restored), "{lifted:?}");
    assert_eq!(user_squads(&kit, &slowed).await, set_of(&[GRACE_SQUAD]));
    assert_eq!(
        swap(&kit, slowed.id).await.held,
        set_of(&[1, 2]),
        "снятое ограничение вернёт настоящие сквады после отсрочки"
    );

    let restricted = kit
        .services
        .subscriptions()
        .restrict_traffic(
            subscription.id,
            &TrafficRestriction::Squad {
                squad: Uuid::from_u128(SLOW),
                previous: Vec::new(),
            },
        )
        .await
        .unwrap();
    assert!(
        matches!(restricted, Restricted::Skipped(_)),
        "{restricted:?}"
    );
    assert_eq!(
        user_squads(&kit, &subscription).await,
        set_of(&[GRACE_SQUAD])
    );
    assert_eq!(swap(&kit, subscription.id).await.held, set_of(&[1, 2]));

    let (_, report) = move_squads(&kit, &tariff, &[1, EXTRA]).await;
    assert_eq!((report.users, report.failed), (2, 0));
    for graced in [&subscription, &slowed] {
        assert_eq!(user_squads(&kit, graced).await, set_of(&[GRACE_SQUAD]));
        assert_eq!(swap(&kit, graced.id).await.held, set_of(&[1, EXTRA]));
    }

    let later = kit.services.now() + Days::days(3);
    assert_eq!(autorenew.grant_grace(later).await.unwrap(), 0);
    assert_eq!(user_squads(&kit, &subscription).await, set_of(&[1, EXTRA]));
    assert_eq!(user_squads(&kit, &slowed).await, set_of(&[1, EXTRA]));
    kit.db.cleanup().await;
}

#[tokio::test]
async fn досылка_сквадов_тарифа_учитывает_начатую_отсрочку() {
    let Some(kit) = kit().await else { return };
    limited_setup(&kit, 2).await;
    let tariff = standard(&kit.services).await;
    let (_, swapped) = lapsed(&kit, &tariff, 9_578).await;
    let autorenew = kit.services.autorenew();
    assert_eq!(autorenew.grant_grace(kit.services.now()).await.unwrap(), 1);
    let mut live = Vec::new();
    for number in [9_579, 9_580] {
        let client_id = client(&kit.services, number).await;
        live.push(provision(&kit, client_id, &tariff, 90).await);
    }
    kit.remna.fail_on("bulk_update_squads", Fault::Unavailable);
    let (moved, report) = move_squads(&kit, &tariff, &[1, EXTRA]).await;
    assert_eq!((report.users, report.failed), (3, 2));
    assert_eq!(swap(&kit, swapped.id).await.held, set_of(&[1, EXTRA]));
    sqlx::query("UPDATE subscription_grace SET held_squads = $2 WHERE subscription_id = $1")
        .bind(swapped.id.0)
        .bind(uuids(&[SLOW]))
        .execute(kit.services.store().pool())
        .await
        .unwrap();
    let late = expire_in(
        &kit,
        &live[0],
        moment(Days::minutes(-5)),
        SubscriptionStatus::Expired,
    )
    .await;
    assert_eq!(autorenew.grant_grace(kit.services.now()).await.unwrap(), 1);
    assert_eq!(swap(&kit, late.id).await.held, set_of(&[1, 2]));

    let (_, report) = move_squads(&kit, &moved, &[1, EXTRA]).await;

    assert_eq!((report.users, report.failed, report.resent), (2, 0, 2));
    let sent = kit.remna.calls_of("bulk_update_squads").pop().unwrap();
    let asked = live[1].remna.as_ref().unwrap().user_id;
    assert_eq!(sent["userIds"], json!([asked]));
    assert_eq!(user_squads(&kit, &live[1]).await, set_of(&[1, EXTRA]));
    assert_eq!(user_squads(&kit, &late).await, set_of(&[GRACE_SQUAD]));
    assert_eq!(swap(&kit, late.id).await.held, set_of(&[1, EXTRA]));
    assert_eq!(
        swap(&kit, swapped.id).await.held,
        set_of(&[SLOW]),
        "принятое раньше повтор не переписывает"
    );
    kit.db.cleanup().await;
}

#[tokio::test]
async fn сквад_отсрочки_проверяется_не_трогает_начатые_отсрочки_и_снимается() {
    let Some(kit) = kit().await else { return };
    kit.remna
        .set_squads(internal(&[1, 2, GRACE_SQUAD, EXTRA, 9]));
    set_grace(&kit, 3).await;
    let tariff = standard(&kit.services).await;
    let autorenew = kit.services.autorenew();
    let (_, before) = lapsed(&kit, &tariff, 9_575).await;
    assert_eq!(autorenew.grant_grace(kit.services.now()).await.unwrap(), 1);

    let admin = kit
        .services
        .auth()
        .upsert_owner("owner@example.com", "очень-надёжный-пароль")
        .await
        .unwrap()
        .0;
    let ops = kit.services.settings_ops();
    let base = kit.services.settings().autorenew;
    for wrong in [1, 9, 77] {
        let refused = ops
            .update_autorenew(
                &AutoRenewSettings {
                    grace_squad: Some(squad(wrong)),
                    ..base
                },
                admin,
            )
            .await
            .unwrap_err();
        assert_eq!(refused.code(), "settings.invalid_field", "сквад {wrong}");
    }
    assert_eq!(kit.services.settings().autorenew.grace_squad, None);
    ops.update_autorenew(
        &AutoRenewSettings {
            grace_squad: Some(squad(GRACE_SQUAD)),
            ..base
        },
        admin,
    )
    .await
    .unwrap();
    kit.services.set_remna(Some(kit.remna.clone()));
    assert_eq!(
        kit.services.settings().autorenew.grace_squad,
        Some(squad(GRACE_SQUAD))
    );
    let with_grace: crate::tariffs::TariffInput = serde_json::from_value(json!({
        "category_id": tariff.category_id,
        "name": "Со сквадом отсрочки",
        "devices": { "included": 3, "extra": null },
        "squads": uuids(&[1, GRACE_SQUAD]),
        "periods": [{ "days": 30, "prices": { "usd": 299 } }],
    }))
    .unwrap();
    assert_eq!(
        kit.services
            .tariffs()
            .create(&with_grace, admin)
            .await
            .unwrap_err()
            .code(),
        "tariff.invalid",
        "сквад отсрочки нельзя добавить в тариф"
    );

    let (client_id, after) = lapsed(&kit, &tariff, 9_576).await;
    assert_eq!(autorenew.grant_grace(kit.services.now()).await.unwrap(), 1);
    assert_eq!(
        user_squads(&kit, &before).await,
        set_of(&[1, 2]),
        "начатую до настройки отсрочку не трогаем"
    );
    assert_eq!(swap(&kit, before.id).await.squad, None);
    assert_eq!(user_squads(&kit, &after).await, set_of(&[GRACE_SQUAD]));

    ops.update_autorenew(
        &AutoRenewSettings {
            grace_squad: None,
            ..kit.services.settings().autorenew
        },
        admin,
    )
    .await
    .unwrap();
    kit.services.set_remna(Some(kit.remna.clone()));
    assert_eq!(autorenew.grant_grace(kit.services.now()).await.unwrap(), 0);
    assert_eq!(
        user_squads(&kit, &after).await,
        set_of(&[1, 2]),
        "сквад убрали из настроек, прежние сквады возвращаются сразу"
    );
    let view = kit
        .services
        .subscriptions()
        .view(after.id, crate::Actor::Client(client_id), false)
        .await
        .unwrap();
    assert_eq!(view.grace.map(|g| g.limited), Some(false));

    set_grace_squad(&kit, Some(GRACE_SQUAD)).await;
    let (_, third) = lapsed(&kit, &tariff, 9_577).await;
    assert_eq!(autorenew.grant_grace(kit.services.now()).await.unwrap(), 1);
    assert_eq!(user_squads(&kit, &third).await, set_of(&[GRACE_SQUAD]));
    kit.remna.set_squads(internal(&[1, 2, EXTRA, 9]));
    set_user_squads(&kit, &third, &[]).await;
    let (_, fourth) = lapsed(&kit, &tariff, 9_578).await;
    assert_eq!(autorenew.grant_grace(kit.services.now()).await.unwrap(), 1);
    assert_eq!(
        user_squads(&kit, &third).await,
        set_of(&[1, 2]),
        "сквад удалили в Remnawave, прежние сквады возвращаются"
    );
    assert_eq!(
        user_squads(&kit, &fourth).await,
        set_of(&[1, 2]),
        "без сквада в Remnawave отсрочка идёт без смены сквадов"
    );
    assert_eq!(swap(&kit, fourth.id).await.squad, None);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn за_сутки_до_конца_ограниченной_отсрочки_приходит_напоминание() {
    let Some(kit) = kit().await else { return };
    set_grace(&kit, 3).await;
    let tariff = standard(&kit.services).await;
    let autorenew = kit.services.autorenew();
    let (_, plain) = lapsed(&kit, &tariff, 9_579).await;
    assert_eq!(autorenew.grant_grace(kit.services.now()).await.unwrap(), 1);
    set_grace_squad(&kit, Some(GRACE_SQUAD)).await;
    let (client_id, limited) = lapsed(&kit, &tariff, 9_580).await;
    assert_eq!(autorenew.grant_grace(kit.services.now()).await.unwrap(), 1);
    let until = limited.mirror.expire_at.unwrap() + Days::days(3);
    assert!(swap(&kit, plain.id).await.squad.is_none());
    jobs(&kit.services).await;

    assert_eq!(
        autorenew
            .grant_grace(until - Days::hours(25))
            .await
            .unwrap(),
        0
    );
    assert!(notices_of(&kit, TEMPLATE_ENDING).await.is_empty(), "рано");
    assert_eq!(
        autorenew
            .grant_grace(until - Days::hours(23))
            .await
            .unwrap(),
        0
    );
    let sent = notices_of(&kit, TEMPLATE_ENDING).await;
    assert_eq!(
        sent.len(),
        1,
        "напоминание только при ограниченной отсрочке"
    );
    assert_eq!(sent[0].0, client_id);
    assert_eq!(sent[0].1["subscription_id"], json!(limited.id));
    assert_eq!(at(&sent[0].1["expire_at"]), until);
    assert_eq!(
        autorenew
            .grant_grace(until - Days::hours(22))
            .await
            .unwrap(),
        0
    );
    assert!(
        notices_of(&kit, TEMPLATE_ENDING).await.is_empty(),
        "одно напоминание"
    );
    kit.db.cleanup().await;
}

const NODE_A: u128 = 0xA1;
const NODE_B: u128 = 0xB1;
const GB: i64 = 1 << 30;

async fn set_grace_traffic(kit: &Kit, bytes: Option<u64>, notify: bool) {
    let mut settings = kit.services.settings().autorenew;
    settings.grace_traffic_bytes = bytes;
    settings.grace_traffic_notify = notify;
    save_autorenew(kit, settings).await;
}

async fn metered_setup(kit: &Kit, days: u32, notify: bool) {
    limited_setup(kit, days).await;
    set_grace_traffic(kit, Some(GB as u64), notify).await;
    kit.remna.refuse_past_expiry();
    kit.remna.set_nodes(vec![
        sn_remnawave::fake::sample_node(Uuid::from_u128(NODE_A), "NL-1", "NL"),
        sn_remnawave::fake::sample_node(Uuid::from_u128(NODE_B), "DE-1", "DE"),
    ]);
}

fn spend(kit: &Kit, subscription: &Subscription, node: u128, at: DateTime<Utc>, bytes: i64) {
    kit.remna.add_node_traffic(
        Uuid::from_u128(node),
        subscription.remna.as_ref().unwrap().user_id,
        at.date_naive(),
        bytes,
    );
}

#[derive(Debug, sqlx::FromRow)]
struct Spent {
    traffic_limit_bytes: Option<i64>,
    traffic_used_bytes: i64,
    cut_at: Option<DateTime<Utc>>,
    exhausted_at: Option<DateTime<Utc>>,
    dropped_at: Option<DateTime<Utc>>,
}

async fn spent(kit: &Kit, id: SubscriptionId) -> Spent {
    sqlx::query_as(
        "SELECT traffic_limit_bytes, traffic_used_bytes, cut_at, exhausted_at, dropped_at \
         FROM subscription_grace WHERE subscription_id = $1 ORDER BY id DESC LIMIT 1",
    )
    .bind(id.0)
    .fetch_one(kit.services.store().pool())
    .await
    .unwrap()
}

#[tokio::test]
async fn израсходованный_лимит_заканчивает_отсрочку_раньше_и_возвращает_сквады() {
    let Some(kit) = kit().await else { return };
    metered_setup(&kit, 3, true).await;
    let tariff = standard(&kit.services).await;
    let (client_id, subscription) = lapsed(&kit, &tariff, 9_601).await;
    set_user_squads(&kit, &subscription, &[1, 2, EXTRA]).await;
    set_user(&kit, &subscription, |user| {
        user.traffic_limit_bytes = 300 * GB
    })
    .await;
    let ended = subscription.mirror.expire_at.unwrap();
    let now = kit.services.now();
    spend(&kit, &subscription, NODE_A, now, 40 * GB);
    let autorenew = kit.services.autorenew();
    assert_eq!(autorenew.grant_grace(now).await.unwrap(), 1);
    let first = spent(&kit, subscription.id).await;
    assert_eq!(first.traffic_limit_bytes, Some(GB));
    assert_eq!(first.traffic_used_bytes, 0, "до отсрочки не считается");

    spend(&kit, &subscription, NODE_A, now, GB / 4);
    let calls = kit.remna.calls_of("node_users_usage").len();
    autorenew.grant_grace(now + Days::minutes(1)).await.unwrap();
    assert_eq!(
        kit.remna.calls_of("node_users_usage").len(),
        calls,
        "чаще раза в пять минут расход не спрашиваем"
    );
    autorenew.grant_grace(now + Days::minutes(5)).await.unwrap();
    assert_eq!(kit.remna.calls_of("node_users_usage").len(), calls + 1);
    assert_eq!(
        spent(&kit, subscription.id).await.traffic_used_bytes,
        GB / 4
    );
    let until = remna_user(&kit, &subscription).await.expire_at;
    assert_eq!(until, ended + Days::days(3));

    spend(&kit, &subscription, NODE_B, now, GB);
    jobs(&kit.services).await;
    let at = now + Days::minutes(10);
    autorenew.grant_grace(at).await.unwrap();
    let user = remna_user(&kit, &subscription).await;
    assert_eq!(user.expire_at, whole_seconds(at + Days::seconds(60)));
    assert_eq!(
        user.traffic_limit_bytes,
        300 * GB,
        "лимит тарифа не меняется"
    );
    assert_eq!(
        user_squads(&kit, &subscription).await,
        set_of(&[GRACE_SQUAD]),
        "полный доступ не открывается, пока срок не вышел"
    );
    let sent = notices_of(&kit, TEMPLATE_EXHAUSTED).await;
    assert_eq!(
        sent.len(),
        1,
        "клиент узнаёт, что трафик отсрочки закончился"
    );
    assert_eq!(sent[0].1["subscription_id"], json!(subscription.id));
    assert!(notices_of(&kit, TEMPLATE_ENDING).await.is_empty());
    let view = kit
        .services
        .subscriptions()
        .view(subscription.id, crate::Actor::Client(client_id), false)
        .await
        .unwrap()
        .grace
        .unwrap();
    assert_eq!(view.until, user.expire_at);
    let traffic = view.traffic.unwrap();
    assert_eq!(traffic.limit_bytes, GB);
    assert_eq!(traffic.used_bytes, GB + GB / 4);
    assert!(traffic.exhausted_at.is_some());

    let drops = kit.remna.calls_of("drop_connections").len();
    autorenew.grant_grace(at + Days::minutes(2)).await.unwrap();
    assert_eq!(
        user_squads(&kit, &subscription).await,
        set_of(&[1, 2, EXTRA])
    );
    assert_eq!(kit.remna.calls_of("drop_connections").len(), drops + 1);
    assert!(spent(&kit, subscription.id).await.dropped_at.is_some());

    let updates = kit.remna.calls_of("update_user").len();
    let usage = kit.remna.calls_of("node_users_usage").len();
    for minutes in [3, 20, 600] {
        assert_eq!(
            autorenew
                .grant_grace(at + Days::minutes(minutes))
                .await
                .unwrap(),
            0,
            "второй отсрочки за то же окончание нет"
        );
    }
    assert_eq!(kit.remna.calls_of("update_user").len(), updates);
    assert_eq!(kit.remna.calls_of("drop_connections").len(), drops + 1);
    assert_eq!(kit.remna.calls_of("node_users_usage").len(), usage);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn оплата_после_израсходованной_отсрочки_учитывает_только_прошедшие_дни() {
    let Some(kit) = kit().await else { return };
    metered_setup(&kit, 3, false).await;
    let tariff = standard(&kit.services).await;
    let (client_id, subscription) = lapsed(&kit, &tariff, 9_602).await;
    set_user_squads(&kit, &subscription, &[1, 2, EXTRA]).await;
    let autorenew = kit.services.autorenew();
    let now = kit.services.now();
    autorenew.grant_grace(now).await.unwrap();
    spend(&kit, &subscription, NODE_A, now, 2 * GB);
    jobs(&kit.services).await;
    let at = now + Days::minutes(6);
    autorenew.grant_grace(at).await.unwrap();
    assert!(
        notices_of(&kit, TEMPLATE_EXHAUSTED).await.is_empty(),
        "без переключателя клиенту не пишем"
    );
    let ended = subscription.mirror.expire_at.unwrap();
    let cut = remna_user(&kit, &subscription).await.expire_at;
    let lapse = {
        let mut conn = kit.services.store().conn().await.unwrap();
        open(&mut conn, subscription.id).await.unwrap().unwrap()
    };
    assert_eq!((lapse.ended_at, lapse.until), (ended, cut));
    assert_eq!(
        lapse.paid_until(cut),
        ended,
        "автопродление идёт по исходной дате"
    );
    autorenew.grant_grace(at + Days::minutes(2)).await.unwrap();
    expire_in(
        &kit,
        &stored(&kit, subscription.id).await,
        cut,
        SubscriptionStatus::Expired,
    )
    .await;
    credit(&kit.services, client_id, 100_000).await;
    let order = buy_with_balance(
        &kit.services,
        client_id,
        cart(&tariff, 30, Some(&subscription)),
    )
    .await;
    fulfil(&kit, &order).await;
    let user = remna_user(&kit, &subscription).await;
    assert_eq!(
        user.expire_at,
        ended + Days::days(30),
        "вычитаются только прошедшие минуты отсрочки"
    );
    assert_eq!(
        user_squads(&kit, &subscription).await,
        set_of(&[1, 2, EXTRA])
    );
    assert_eq!(rows(&kit, subscription.id).await[0].0, "settled");
    let updates = kit.remna.calls_of("update_user").len();
    autorenew.grant_grace(at + Days::minutes(5)).await.unwrap();
    assert_eq!(kit.remna.calls_of("update_user").len(), updates);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn сбой_посреди_досрочного_окончания_доводится_следующим_проходом() {
    let Some(kit) = kit().await else { return };
    metered_setup(&kit, 3, true).await;
    let tariff = standard(&kit.services).await;
    let (_, lost) = lapsed(&kit, &tariff, 9_603).await;
    let (_, refused) = lapsed(&kit, &tariff, 9_604).await;
    for subscription in [&lost, &refused] {
        set_user_squads(&kit, subscription, &[1, 2, EXTRA]).await;
    }
    let autorenew = kit.services.autorenew();
    let now = kit.services.now();
    assert_eq!(autorenew.grant_grace(now).await.unwrap(), 2);
    spend(&kit, &lost, NODE_A, now, 2 * GB);
    spend(&kit, &refused, NODE_A, now, 2 * GB);
    jobs(&kit.services).await;

    kit.remna.fail_on("node_users_usage", Fault::ServerError);
    autorenew.grant_grace(now + Days::minutes(5)).await.unwrap();
    assert_eq!(spent(&kit, lost.id).await.traffic_used_bytes, 0);

    kit.remna.fail_on("update_user", Fault::TimeoutAfterApply);
    kit.remna.fail_on("update_user", Fault::ServerError);
    let at = now + Days::minutes(6);
    autorenew.grant_grace(at).await.unwrap();
    assert!(spent(&kit, lost.id).await.exhausted_at.is_some());
    let half = spent(&kit, refused.id).await;
    assert!(half.cut_at.is_some() && half.exhausted_at.is_none());
    assert_eq!(
        user_squads(&kit, &refused).await,
        set_of(&[GRACE_SQUAD]),
        "сквады не потеряны"
    );
    assert_eq!(swap(&kit, refused.id).await.held, set_of(&[1, 2, EXTRA]));

    autorenew.grant_grace(at + Days::minutes(1)).await.unwrap();
    assert!(spent(&kit, refused.id).await.exhausted_at.is_some());
    assert_eq!(notices_of(&kit, TEMPLATE_EXHAUSTED).await.len(), 2);

    sqlx::query(
        "UPDATE subscription_grace SET exhausted_at = NULL, grace_until = expired_at + interval '3 days' \
         WHERE subscription_id = $1",
    )
    .bind(refused.id.0)
    .execute(kit.services.store().pool())
    .await
    .unwrap();
    let updates = kit.remna.calls_of("update_user").len();
    autorenew.grant_grace(at + Days::seconds(90)).await.unwrap();
    assert!(
        spent(&kit, refused.id).await.exhausted_at.is_some(),
        "панель остановилась после ответа Remnawave: запись доведена без второй правки"
    );
    assert_eq!(kit.remna.calls_of("update_user").len(), updates);

    autorenew.grant_grace(at + Days::minutes(5)).await.unwrap();
    for subscription in [&lost, &refused] {
        assert_eq!(
            user_squads(&kit, subscription).await,
            set_of(&[1, 2, EXTRA])
        );
    }
    kit.db.cleanup().await;
}

#[tokio::test]
async fn лимит_отсрочки_считает_через_полночь_и_не_трогает_чужие_сроки() {
    let Some(kit) = kit().await else { return };
    metered_setup(&kit, 5, false).await;
    set_grace_squad(&kit, None).await;
    let tariff = standard(&kit.services).await;
    let (_, steady) = lapsed(&kit, &tariff, 9_605).await;
    let (_, moved) = lapsed(&kit, &tariff, 9_606).await;
    let autorenew = kit.services.autorenew();
    let now = kit.services.now();
    assert_eq!(autorenew.grant_grace(now).await.unwrap(), 2);
    let tomorrow = now + Days::days(1);
    let later = now + Days::days(2);
    for subscription in [&steady, &moved] {
        spend(&kit, subscription, NODE_A, now, GB / 4);
        spend(&kit, subscription, NODE_B, tomorrow, GB / 4);
        spend(&kit, subscription, NODE_A, later, GB / 4);
    }
    autorenew.grant_grace(later).await.unwrap();
    assert_eq!(
        spent(&kit, steady.id).await.traffic_used_bytes,
        GB / 4 * 3,
        "пропущенные дни досчитываются"
    );
    for subscription in [&steady, &moved] {
        spend(&kit, subscription, NODE_A, later, GB);
    }
    let extended = whole_seconds(later + Days::days(10));
    set_user(&kit, &moved, |user| user.expire_at = extended).await;
    autorenew
        .grant_grace(later + Days::minutes(6))
        .await
        .unwrap();
    assert!(
        spent(&kit, steady.id).await.exhausted_at.is_some(),
        "лимит работает и без сквада отсрочки"
    );
    let row = spent(&kit, moved.id).await;
    assert!(row.exhausted_at.is_none() && row.cut_at.is_none());
    assert_eq!(
        remna_user(&kit, &moved).await.expire_at,
        extended,
        "срок, который поменял оператор, не трогаем"
    );
    let drops = kit.remna.calls_of("drop_connections").len();
    autorenew
        .grant_grace(later + Days::minutes(8))
        .await
        .unwrap();
    assert_eq!(kit.remna.calls_of("drop_connections").len(), drops + 1);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn без_лимита_отсрочка_не_спрашивает_расход_а_выключение_останавливает_учёт() {
    let Some(kit) = kit().await else { return };
    metered_setup(&kit, 3, false).await;
    set_grace_traffic(&kit, None, false).await;
    let tariff = standard(&kit.services).await;
    let (client_id, subscription) = lapsed(&kit, &tariff, 9_607).await;
    let autorenew = kit.services.autorenew();
    let now = kit.services.now();
    assert_eq!(autorenew.grant_grace(now).await.unwrap(), 1);
    spend(&kit, &subscription, NODE_A, now, 50 * GB);
    set_grace_traffic(&kit, Some(GB as u64), false).await;
    let nodes = kit.remna.calls_of("nodes").len();
    autorenew
        .grant_grace(now + Days::minutes(10))
        .await
        .unwrap();
    assert_eq!(kit.remna.calls_of("nodes").len(), nodes);
    assert!(kit.remna.calls_of("node_users_usage").is_empty());
    let view = kit
        .services
        .subscriptions()
        .view(subscription.id, crate::Actor::Client(client_id), false)
        .await
        .unwrap()
        .grace
        .unwrap();
    assert_eq!(view.traffic, None, "начатые отсрочки остаются без лимита");
    assert!(
        serde_json::to_value(view).unwrap().get("traffic").is_none(),
        "ответ API без лимита прежний"
    );

    let (_, metered) = lapsed(&kit, &tariff, 9_608).await;
    autorenew
        .grant_grace(now + Days::minutes(11))
        .await
        .unwrap();
    assert_eq!(kit.remna.calls_of("node_users_usage").len(), 1);
    set_grace_traffic(&kit, None, false).await;
    spend(&kit, &metered, NODE_A, now, 50 * GB);
    autorenew
        .grant_grace(now + Days::minutes(30))
        .await
        .unwrap();
    assert_eq!(kit.remna.calls_of("node_users_usage").len(), 1);
    assert!(spent(&kit, metered.id).await.cut_at.is_none());

    let admin = kit
        .services
        .auth()
        .upsert_owner("owner@example.com", "очень-надёжный-пароль")
        .await
        .unwrap()
        .0;
    let mut settings = kit.services.settings().autorenew;
    for bad in [0, 1_000, 20_000 * GB as u64] {
        settings.grace_traffic_bytes = Some(bad);
        assert!(
            kit.services
                .settings_ops()
                .update_autorenew(&settings, admin)
                .await
                .is_err()
        );
    }
    let old: AutoRenewSettings =
        serde_json::from_value(json!({ "grace_days": 3, "grace_squad": null })).unwrap();
    assert_eq!(old.grace_traffic_bytes, None);
    assert!(!old.grace_traffic_notify);
    kit.db.cleanup().await;
}
