use super::*;
use crate::checkout::testkit::*;
use chrono::Duration;
use sn_domain::ids::{AdminId, TariffId};
use sn_domain::subscription::SubscriptionKind;
use sn_remnawave::fake::Fault;
use sn_store::{SubscriptionCursor, SubscriptionFilter, SubscriptionOrder, SubscriptionState};

const ADMIN: Actor = Actor::Admin(AdminId(1));

struct Seed<'a> {
    client: ClientId,
    tariff: Option<TariffId>,
    kind: &'a str,
    status: Option<&'a str>,
    days: Option<i64>,
    autorenew: bool,
    missing: bool,
}

impl Seed<'_> {
    fn paid(client: ClientId, days: i64) -> Self {
        Seed {
            client,
            tariff: None,
            kind: "paid",
            status: Some("active"),
            days: Some(days),
            autorenew: false,
            missing: false,
        }
    }
}

async fn seed(kit: &Kit, seed: Seed<'_>) -> SubscriptionId {
    let mut conn = kit.services.store().conn().await.unwrap();
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO subscriptions (client_id, tariff_id, kind, status, expire_at, autorenew_enabled, remna_missing_at) \
         VALUES ($1, $2, $3, $4, $5, $6, $7) RETURNING id",
    )
    .bind(seed.client.0)
    .bind(seed.tariff.map(|t| t.0))
    .bind(seed.kind)
    .bind(seed.status)
    .bind(seed.days.map(|d| moment(Duration::days(d))))
    .bind(seed.autorenew)
    .bind(seed.missing.then(Utc::now))
    .fetch_one(conn.conn())
    .await
    .unwrap();
    SubscriptionId(id)
}

async fn page(
    kit: &Kit,
    raw: &[(&str, &str)],
    order: SubscriptionOrder,
    after: Option<SubscriptionCursor>,
    limit: u32,
) -> (Vec<SubscriptionId>, Option<SubscriptionCursor>) {
    let filter = SubscriptionFilter::from_query(raw.iter().copied()).unwrap();
    let page = kit
        .services
        .subscriptions()
        .list_all(&filter, order, after, limit)
        .await
        .unwrap();
    (
        page.items.iter().map(|i| i.subscription.id).collect(),
        page.next,
    )
}

async fn found(kit: &Kit, raw: &[(&str, &str)]) -> Vec<SubscriptionId> {
    page(kit, raw, SubscriptionOrder::Oldest, None, 50).await.0
}

async fn stored(kit: &Kit, id: SubscriptionId) -> Subscription {
    let mut conn = kit.services.store().conn().await.unwrap();
    conn.subscriptions().get(id).await.unwrap()
}

async fn journal(kit: &Kit, id: SubscriptionId) -> Vec<serde_json::Value> {
    let mut conn = kit.services.store().conn().await.unwrap();
    conn.audit()
        .for_entity("subscription", id.0, 50)
        .await
        .unwrap()
        .into_iter()
        .filter(|r| r.action == actions::DELETED)
        .map(|r| r.details)
        .collect()
}

async fn autorenew_on(kit: &Kit, id: SubscriptionId) {
    kit.services
        .subscriptions()
        .set_autorenew(id, true, None, ADMIN)
        .await
        .unwrap();
}

#[tokio::test]
async fn каждый_отбор_и_поиск_находят_свои_подписки() {
    let Some(kit) = kit().await else { return };
    let tariff = standard(&kit.services).await;
    let anna = client(&kit.services, 8_001).await;
    let boris = client(&kit.services, 8_002).await;
    let blocked = client(&kit.services, 8_003).await;
    let long = seed(
        &kit,
        Seed {
            tariff: Some(tariff.id),
            autorenew: true,
            ..Seed::paid(anna, 40)
        },
    )
    .await;
    let trial = seed(
        &kit,
        Seed {
            kind: "trial",
            ..Seed::paid(anna, 2)
        },
    )
    .await;
    let expired = seed(
        &kit,
        Seed {
            status: Some("expired"),
            kind: "gift",
            ..Seed::paid(boris, -5)
        },
    )
    .await;
    let limited = seed(
        &kit,
        Seed {
            status: Some("limited"),
            kind: "manual",
            ..Seed::paid(boris, 10)
        },
    )
    .await;
    let off = seed(
        &kit,
        Seed {
            status: Some("disabled"),
            ..Seed::paid(boris, 100)
        },
    )
    .await;
    let missing = seed(
        &kit,
        Seed {
            missing: true,
            ..Seed::paid(boris, 100)
        },
    )
    .await;
    let fresh = seed(
        &kit,
        Seed {
            status: None,
            days: None,
            ..Seed::paid(boris, 0)
        },
    )
    .await;
    let banned = seed(&kit, Seed::paid(blocked, 100)).await;
    let gone = seed(&kit, Seed::paid(anna, 100)).await;
    {
        let mut conn = kit.services.store().conn().await.unwrap();
        sqlx::query("UPDATE subscriptions SET ended_at = now() WHERE id = $1")
            .bind(gone.0)
            .execute(conn.conn())
            .await
            .unwrap();
        sqlx::query("UPDATE clients SET status = 'blocked' WHERE id = $1")
            .bind(blocked.0)
            .execute(conn.conn())
            .await
            .unwrap();
        sqlx::query("UPDATE subscriptions SET short_uuid = 'LinkOfAnna' WHERE id = $1")
            .bind(trial.0)
            .execute(conn.conn())
            .await
            .unwrap();
    }

    assert_eq!(
        found(&kit, &[]).await,
        vec![long, trial, expired, limited, off, missing, fresh, banned]
    );
    assert_eq!(
        found(&kit, &[("status", "active")]).await,
        vec![long, trial]
    );
    assert_eq!(found(&kit, &[("status", "expiring")]).await, vec![trial]);
    assert_eq!(found(&kit, &[("status", "expired")]).await, vec![expired]);
    assert_eq!(found(&kit, &[("status", "limited")]).await, vec![limited]);
    assert_eq!(
        found(&kit, &[("status", "disabled")]).await,
        vec![off, banned]
    );
    assert_eq!(found(&kit, &[("status", "missing")]).await, vec![missing]);
    assert_eq!(found(&kit, &[("status", "unknown")]).await, vec![fresh]);
    assert_eq!(
        found(&kit, &[("kind", "trial,gift")]).await,
        vec![trial, expired]
    );
    let id = tariff.id.0.to_string();
    assert_eq!(found(&kit, &[("tariff", &id)]).await, vec![long]);
    assert_eq!(
        found(&kit, &[("tariff", "none"), ("status", "active")]).await,
        vec![trial]
    );
    assert_eq!(found(&kit, &[("ends", "10")]).await, vec![trial, limited]);
    assert_eq!(found(&kit, &[("ended", "7")]).await, vec![expired]);
    assert!(found(&kit, &[("ended", "3")]).await.is_empty());
    assert_eq!(found(&kit, &[("autorenew", "yes")]).await, vec![long]);
    assert_eq!(found(&kit, &[("autorenew", "no")]).await.len(), 7);
    assert_eq!(found(&kit, &[("q", "@user8001")]).await, vec![long, trial]);
    assert_eq!(
        found(&kit, &[("q", "https://sub.example.com/LinkOfAnna")]).await,
        vec![trial],
        "по ссылке находится одна подписка, а не все подписки клиента"
    );
    assert!(found(&kit, &[("q", "@никто")]).await.is_empty());

    let filter = SubscriptionFilter::from_query([("status", "expiring")]).unwrap();
    let row = kit
        .services
        .subscriptions()
        .list_all(&filter, SubscriptionOrder::Newest, None, 50)
        .await
        .unwrap()
        .items
        .remove(0);
    assert_eq!(row.state, SubscriptionState::Expiring);
    assert_eq!(row.subscription.kind, SubscriptionKind::Trial);
    assert_eq!(row.client_id, anna);
    assert_eq!(row.telegram_username.as_deref(), Some("user8001"));
    assert!(
        kit.remna.calls().is_empty(),
        "список не обращается к Remnawave: {:?}",
        kit.remna.calls()
    );
    kit.db.cleanup().await;
}

#[tokio::test]
async fn страницы_не_повторяют_и_не_теряют_строки_когда_приходят_новые() {
    let Some(kit) = kit().await else { return };
    let owner = client(&kit.services, 8_101).await;
    let mut known = Vec::new();
    for days in [5, 3, 3, 9, 1, -2, -10] {
        known.push(seed(&kit, Seed::paid(owner, days)).await);
    }
    for _ in 0..2 {
        known.push(
            seed(
                &kit,
                Seed {
                    status: None,
                    days: None,
                    ..Seed::paid(owner, 0)
                },
            )
            .await,
        );
    }
    for (order, expected) in [
        (SubscriptionOrder::Newest, vec![8, 7, 6, 5, 4, 3, 2, 1, 0]),
        (SubscriptionOrder::Oldest, vec![0, 1, 2, 3, 4, 5, 6, 7, 8]),
        (
            SubscriptionOrder::EndsFirst,
            vec![4, 1, 2, 0, 3, 5, 6, 7, 8],
        ),
        (SubscriptionOrder::EndsLast, vec![6, 5, 3, 0, 2, 1, 4, 8, 7]),
    ] {
        let expected: Vec<SubscriptionId> = expected.into_iter().map(|i| known[i]).collect();
        let mut seen = Vec::new();
        let mut added = Vec::new();
        let mut after = None;
        loop {
            let (ids, next) = page(&kit, &[], order, after, 2).await;
            assert!(ids.len() <= 2);
            seen.extend(ids);
            added.push(seed(&kit, Seed::paid(owner, 4)).await);
            match next {
                Some(next) => after = SubscriptionCursor::parse(&next.to_string()),
                None => break,
            }
            assert!(seen.len() < 40, "страницы зациклились: {order:?}");
        }
        let mut unique = seen.clone();
        unique.sort_by_key(|id| id.0);
        unique.dedup();
        assert_eq!(unique.len(), seen.len(), "{order:?}: {seen:?}");
        seen.retain(|id| known.contains(id));
        assert_eq!(seen, expected, "{order:?}");
        let mut conn = kit.services.store().conn().await.unwrap();
        for id in added {
            sqlx::query("DELETE FROM subscriptions WHERE id = $1")
                .bind(id.0)
                .execute(conn.conn())
                .await
                .unwrap();
        }
    }
    kit.db.cleanup().await;
}

#[tokio::test]
async fn подписка_закончилась_между_страницами_а_остальные_не_потерялись() {
    let Some(kit) = kit().await else { return };
    let owner = client(&kit.services, 8_151).await;
    let mut known = Vec::new();
    for days in [1, 3, 5, -2] {
        known.push(seed(&kit, Seed::paid(owner, days)).await);
    }
    let filter = SubscriptionFilter::default();
    let mut conn = kit.services.store().conn().await.unwrap();
    let mut seen = Vec::new();
    let mut after = None;
    for day in [0, 2, 4, 6] {
        let page = conn
            .subscriptions()
            .list_page(
                &filter,
                SubscriptionOrder::EndsFirst,
                after,
                1,
                moment(Duration::days(day)),
            )
            .await
            .unwrap();
        seen.extend(page.items.iter().map(|i| i.subscription.id));
        after = page.next;
    }
    assert_eq!(seen, known);
    assert!(after.is_none());
    drop(conn);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn отмеченные_удаляются_а_повтор_того_же_запроса_ничего_не_портит() {
    let Some(kit) = kit().await else { return };
    let tariff = standard(&kit.services).await;
    let owner = client(&kit.services, 8_201).await;
    let first = provision(&kit, owner, &tariff, 30).await;
    let user = remna_user(&kit, &first).await.id;
    autorenew_on(&kit, first.id).await;
    let bare = seed(
        &kit,
        Seed {
            kind: "manual",
            status: Some("expired"),
            ..Seed::paid(owner, -1)
        },
    )
    .await;
    let kept = seed(&kit, Seed::paid(owner, 30)).await;
    let orders_before = {
        let mut conn = kit.services.store().conn().await.unwrap();
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM orders")
            .fetch_one(conn.conn())
            .await
            .unwrap()
    };
    jobs(&kit.services).await;

    let ids = [first.id, bare, first.id, SubscriptionId(999_999)];
    let preview = kit
        .services
        .subscriptions()
        .delete_preview(&ids)
        .await
        .unwrap();
    assert_eq!(
        preview,
        SubscriptionDeletePreview {
            requested: 3,
            found: 2,
            missing: vec![SubscriptionId(999_999)],
            clients: 1,
            active: 1,
            paid: 1,
            paid_active: 1,
            autorenew: 1,
        }
    );

    let outcome = kit
        .services
        .subscriptions()
        .delete_many(&ids, ADMIN)
        .await
        .unwrap();
    assert_eq!(outcome.deleted, vec![first.id, bare]);
    assert_eq!(outcome.already, vec![SubscriptionId(999_999)]);
    assert!(outcome.failed.is_empty() && outcome.stopped.is_none());
    assert!(kit.remna.user(user).is_none());
    let ended_at = stored(&kit, first.id).await.ended_at.unwrap();
    assert!(!stored(&kit, first.id).await.autorenew.enabled);
    assert!(stored(&kit, kept).await.ended_at.is_none());

    let again = kit
        .services
        .subscriptions()
        .delete_many(&ids, ADMIN)
        .await
        .unwrap();
    assert!(again.deleted.is_empty() && again.failed.is_empty());
    assert_eq!(again.already.len(), 3);
    assert_eq!(stored(&kit, first.id).await.ended_at, Some(ended_at));
    assert_eq!(kit.remna.calls_of("delete_user").len(), 1);
    let entries = journal(&kit, first.id).await;
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0]["bulk"], true);
    assert!(
        jobs(&kit.services)
            .await
            .iter()
            .all(|job| !matches!(job, JobPayload::Notify { .. })),
        "клиенту ничего не пишем"
    );
    let mut conn = kit.services.store().conn().await.unwrap();
    let orders: i64 = sqlx::query_scalar("SELECT count(*) FROM orders")
        .fetch_one(conn.conn())
        .await
        .unwrap();
    assert_eq!(orders, orders_before, "история покупок остаётся");
    drop(conn);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn недоступная_remnawave_останавливает_порцию_и_не_трогает_автопродление() {
    let Some(kit) = kit().await else { return };
    let tariff = standard(&kit.services).await;
    let mut subs = Vec::new();
    for n in 0..3 {
        let owner = client(&kit.services, 8_301 + n).await;
        let sub = provision(&kit, owner, &tariff, 30).await;
        autorenew_on(&kit, sub.id).await;
        subs.push(sub);
    }
    let bare = seed(&kit, Seed::paid(subs[0].client_id, 30)).await;
    let ids: Vec<SubscriptionId> = subs.iter().map(|s| s.id).chain([bare]).collect();
    kit.services
        .subscriptions()
        .delete_many(&ids[..1], ADMIN)
        .await
        .unwrap();

    kit.remna.fail_on("delete_user", Fault::Timeout);
    let before = kit.remna.calls_of("delete_user").len();
    let outcome = kit
        .services
        .subscriptions()
        .delete_many(&ids, ADMIN)
        .await
        .unwrap();
    assert_eq!(kit.remna.calls_of("delete_user").len() - before, 1);
    assert!(outcome.deleted.is_empty());
    assert_eq!(outcome.already, vec![ids[0]]);
    assert!(outcome.stopped.is_some());
    let codes: Vec<_> = outcome
        .failed
        .iter()
        .map(|(id, err)| (*id, err.code()))
        .collect();
    assert_eq!(
        codes,
        vec![
            (ids[1], "remnawave.unavailable"),
            (ids[2], SUBSCRIPTION_SKIPPED),
            (ids[3], SUBSCRIPTION_SKIPPED),
        ]
    );
    for sub in &subs[1..] {
        let now = stored(&kit, sub.id).await;
        assert!(now.ended_at.is_none());
        assert!(now.autorenew.enabled, "автопродление осталось включённым");
        assert!(journal(&kit, sub.id).await.is_empty());
    }

    let again = kit
        .services
        .subscriptions()
        .delete_many(&ids, ADMIN)
        .await
        .unwrap();
    assert_eq!(again.deleted, ids[1..].to_vec());
    kit.db.cleanup().await;
}

#[tokio::test]
async fn кнопка_в_карточке_тоже_не_теряет_автопродление_при_сбое() {
    let Some(kit) = kit().await else { return };
    let tariff = standard(&kit.services).await;
    let owner = client(&kit.services, 8_401).await;
    let sub = provision(&kit, owner, &tariff, 30).await;
    autorenew_on(&kit, sub.id).await;
    kit.remna.fail_on("delete_user", Fault::ServerError);
    let ops = kit.services.subscriptions();
    assert!(ops.end_by_admin(sub.id, ADMIN).await.is_err());
    let now = stored(&kit, sub.id).await;
    assert!(now.ended_at.is_none() && now.autorenew.enabled);
    ops.end_by_admin(sub.id, ADMIN).await.unwrap();
    assert_eq!(
        ops.end_by_admin(sub.id, ADMIN).await.unwrap_err().code(),
        "subscription.ended"
    );
    let entries = journal(&kit, sub.id).await;
    assert_eq!(entries.len(), 1);
    assert!(entries[0].get("bulk").is_none());
    kit.db.cleanup().await;
}

#[tokio::test]
async fn пустой_и_слишком_длинный_список_отклоняются() {
    let Some(kit) = kit().await else { return };
    let ops = kit.services.subscriptions();
    let many: Vec<SubscriptionId> = (1..=1_001).map(SubscriptionId).collect();
    for result in [
        ops.delete_preview(&[]).await.err(),
        ops.delete_preview(&many).await.err(),
        ops.delete_many(&[], ADMIN).await.err(),
        ops.delete_many(&many[..51], ADMIN).await.err(),
    ] {
        assert_eq!(result.unwrap().code(), SUBSCRIPTION_BULK_LIMIT);
    }
    kit.db.cleanup().await;
}
