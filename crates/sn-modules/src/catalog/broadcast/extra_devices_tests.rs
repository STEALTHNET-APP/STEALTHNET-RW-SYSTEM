use super::auto::{self, ReachQuery, RuleDraft, Trigger, Unit};
use super::auto_promo_tests::{fired, now_of};
use super::tests::{FakeSender, code, context_with, draft, tg_client};
use super::*;
use sn_store::Store;
use sn_store::testing::test_store;

async fn tariff(store: &Store, name: &str) -> i64 {
    let mut conn = store.conn().await.unwrap();
    sqlx::query_scalar(
        "WITH k AS (INSERT INTO tariff_categories (name) VALUES ('Обычные') RETURNING id) \
         INSERT INTO tariffs (category_id, name) SELECT id, $1 FROM k RETURNING id",
    )
    .bind(name)
    .fetch_one(conn.conn())
    .await
    .unwrap()
}

async fn holds(store: &Store, client: ClientId, tariff: i64, extra: i32) {
    let mut conn = store.conn().await.unwrap();
    sqlx::query(
        "INSERT INTO subscriptions (client_id, tariff_id, kind, extra_devices, expire_at, first_connected_at) \
         VALUES ($1, $2, 'paid', $3, now() + interval '30 days', now())",
    )
    .bind(client.0)
    .bind(tariff)
    .bind(extra)
    .execute(conn.conn())
    .await
    .unwrap();
}

fn of(value: serde_json::Value) -> Audience {
    serde_json::from_value(value).unwrap()
}

async fn chats(store: &Store, id: i64) -> Vec<i64> {
    let mut conn = store.conn().await.unwrap();
    sqlx::query_scalar(
        "SELECT chat_id FROM broadcast_recipients WHERE broadcast_id = $1 ORDER BY chat_id",
    )
    .bind(id)
    .fetch_all(conn.conn())
    .await
    .unwrap()
}

#[tokio::test]
async fn рассылка_уходит_ровно_тем_кого_показал_счётчик() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let ctx = context_with(store, Some(FakeSender::new()), None);
    let wide = tariff(store, "Широкий").await;
    let plain = tariff(store, "Простой").await;
    for (chat, plans) in [
        (4101, vec![(wide, 2)]),
        (4102, vec![(wide, 3)]),
        (4103, vec![(wide, 5)]),
        (4104, vec![(plain, 4)]),
        (4105, vec![(wide, 0), (plain, 4)]),
        (4106, vec![(wide, 3), (wide, 4)]),
        (4107, vec![]),
    ] {
        let client = tg_client(store, chat).await;
        for (tariff, extra) in plans {
            holds(store, client, tariff, extra).await;
        }
    }
    for (audience, label, expected) in [
        (
            serde_json::json!({"kind": "filter", "tariff": [wide], "extra_from": 3}),
            "Тариф «Широкий», доп. устройств от 3",
            vec![4102, 4103, 4106],
        ),
        (
            serde_json::json!({"kind": "filter", "tariff": [wide], "extra_from": 3, "extra_to": 4, "status": "active"}),
            "Тариф «Широкий», доп. устройств от 3 до 4, подписка действует",
            vec![4102, 4106],
        ),
        (
            serde_json::json!({"kind": "filter", "extra_to": 0}),
            "Без доп. устройств",
            vec![4105],
        ),
        (
            serde_json::json!({"kind": "filter", "tariff": [wide]}),
            "Тариф «Широкий»",
            vec![4101, 4102, 4103, 4105, 4106],
        ),
    ] {
        let found = reach(&ctx, of(audience.clone())).await.unwrap();
        let created = create(&ctx, &draft("Привет", of(audience.clone())), None)
            .await
            .unwrap();
        assert_eq!(created.audience_label, label);
        assert_eq!(serde_json::to_value(&created.audience).unwrap(), audience);
        start(&ctx, created.id, None, None).await.unwrap();
        let sent = chats(store, created.id).await;
        assert_eq!(sent, expected, "{label}");
        assert_eq!(found.recipients, i64::try_from(sent.len()).unwrap());
    }
    db.cleanup().await;
}

#[tokio::test]
async fn неверный_диапазон_не_превращается_в_рассылку_всем() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let ctx = context_with(store, Some(FakeSender::new()), None);
    tg_client(store, 4201).await;
    for bad in [
        serde_json::json!({"kind": "filter", "extra_from": 5, "extra_to": 3}),
        serde_json::json!({"kind": "filter", "extra_from": -1}),
        serde_json::json!({"kind": "filter", "extra_to": 1001}),
    ] {
        assert_eq!(
            code(reach(&ctx, of(bad.clone())).await.unwrap_err()),
            "broadcast.invalid",
            "{bad}"
        );
        assert_eq!(
            code(
                create(&ctx, &draft("Привет", of(bad.clone())), None)
                    .await
                    .unwrap_err()
            ),
            "broadcast.invalid",
            "{bad}"
        );
    }
    assert!(
        serde_json::from_value::<Audience>(
            serde_json::json!({"kind": "filter", "extra_from": "много"})
        )
        .is_err()
    );
    db.cleanup().await;
}

async fn ends(store: &Store, client: ClientId, tariff: i64, extra: i32, at: DateTime<Utc>) {
    let mut conn = store.conn().await.unwrap();
    sqlx::query(
        "INSERT INTO subscriptions (client_id, tariff_id, kind, extra_devices, expire_at, first_connected_at) \
         VALUES ($1, $2, 'paid', $3, $4, now())",
    )
    .bind(client.0)
    .bind(tariff)
    .bind(extra)
    .bind(at)
    .execute(conn.conn())
    .await
    .unwrap();
}

fn rule(trigger: Trigger, audience: serde_json::Value) -> RuleDraft {
    serde_json::from_value(serde_json::json!({
        "trigger": trigger, "amount": 3, "unit": "days", "channel": "bot",
        "text": "Скоро закончится", "enabled": true, "audience": audience,
    }))
    .unwrap()
}

#[tokio::test]
async fn правило_смотрит_доп_устройства_у_подписки_по_которой_сработало() {
    let Some(db) = test_store().await else {
        return;
    };
    let store = &db.store;
    let ctx = context_with(store, Some(FakeSender::new()), None);
    let now = now_of(store).await;
    let wide = tariff(store, "Широкий").await;
    let plain = tariff(store, "Простой").await;
    let soon = now + chrono::Duration::days(3) - chrono::Duration::hours(1);
    let later = now + chrono::Duration::days(20);
    let mut clients = Vec::new();
    for (chat, plans) in [
        (4301, vec![(wide, 3, soon)]),
        (4302, vec![(wide, 2, soon)]),
        (4303, vec![(wide, 0, soon), (plain, 4, later)]),
        (4304, vec![(wide, 0, soon), (wide, 4, later)]),
        (4305, vec![(plain, 5, soon)]),
        (4306, vec![(wide, 5, soon), (plain, 0, later)]),
    ] {
        let client = tg_client(store, chat).await;
        for (plan, extra, at) in plans {
            ends(store, client, plan, extra, at).await;
        }
        clients.push(client.0);
    }
    let mut rules = Vec::new();
    for (audience, label, expected) in [
        (
            serde_json::json!({"extra_from": 3}),
            Some("доп. устройств от 3"),
            vec![0, 4, 5],
        ),
        (
            serde_json::json!({"tariff": [wide], "extra_from": 3}),
            None,
            vec![0, 5],
        ),
        (
            serde_json::json!({"extra_to": 0}),
            Some("без доп. устройств"),
            vec![2, 3],
        ),
        (
            serde_json::json!({"extra_from": 2, "extra_to": 3}),
            Some("доп. устройств от 2 до 3"),
            vec![0, 1],
        ),
        (
            serde_json::json!({"tariff": [wide]}),
            None,
            vec![0, 1, 2, 3, 5],
        ),
        (serde_json::json!({}), None, vec![0, 1, 2, 3, 4, 5]),
    ] {
        let draft = rule(Trigger::Expiring, audience.clone());
        let found = auto::rule_reach(
            &ctx,
            &ReachQuery {
                trigger: Trigger::Expiring,
                amount: 3,
                unit: Unit::Days,
                percent: None,
                with_autorenew: false,
                id: None,
                audience: draft.audience.clone(),
                promo: None,
            },
        )
        .await
        .unwrap();
        assert_eq!(
            found.cases,
            i64::try_from(expected.len()).unwrap(),
            "{audience}"
        );
        let saved = auto::create_rule(&ctx, &draft, None).await.unwrap();
        if let Some(label) = label {
            assert!(
                saved
                    .audience_label
                    .as_deref()
                    .unwrap_or_default()
                    .to_lowercase()
                    .contains(label),
                "{:?}",
                saved.audience_label
            );
        }
        rules.push((saved.id, audience, expected));
    }
    auto::check(&ctx, now).await.unwrap();
    for (id, audience, expected) in rules {
        let mut want: Vec<i64> = expected.into_iter().map(|i| clients[i]).collect();
        want.sort_unstable();
        assert_eq!(fired(store, id).await, want, "{audience}");
    }
    db.cleanup().await;
}

#[test]
fn правило_без_действующей_подписки_не_принимает_доп_устройства() {
    let of = |value: serde_json::Value| {
        serde_json::from_value::<sn_store::ClientConditions>(value).unwrap()
    };
    for trigger in Trigger::ALL {
        for value in [
            serde_json::json!({"extra_from": 3}),
            serde_json::json!({"extra_to": 0}),
        ] {
            let checked = auto::check_audience(trigger, Some(&of(value.clone())));
            if trigger.has_autorenew() {
                assert_eq!(checked.unwrap(), Some(of(value)), "{trigger:?}");
            } else {
                assert_eq!(
                    code(checked.unwrap_err()),
                    "broadcast.invalid",
                    "{trigger:?}"
                );
            }
        }
    }
    assert_eq!(
        code(
            auto::check_audience(
                Trigger::Expiring,
                Some(&of(serde_json::json!({"extra_from": 5, "extra_to": 3})))
            )
            .unwrap_err()
        ),
        "broadcast.invalid"
    );
}
