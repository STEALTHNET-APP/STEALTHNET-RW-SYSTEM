use super::*;
use sn_store::testing::test_store;

#[tokio::test]
async fn причины_ухода_видны_только_при_включённом_модуле() {
    let Some(db) = test_store().await else {
        return;
    };
    let seed = Seed {
        store: db.store.clone(),
    };
    let query = || month(3, Compare::Prev);
    assert!(
        ctx_report(&db.store, "retention", query())
            .await
            .metric("leaving")
            .is_none()
    );
    let batch = seed
        .scalar(
            "INSERT INTO broadcasts (text, audience, status) VALUES ('?', '{\"kind\": \"all\"}'::jsonb, 'done') RETURNING id",
        )
        .await;
    seed.exec(&format!(
        "INSERT INTO leaving_batches (broadcast_id, day, locale, stamp, since, answers) \
         VALUES ({batch}, '2026-03-05', 'ru', 'x', now(), '{{}}'::jsonb)"
    ))
    .await;
    seed.exec("INSERT INTO module_states (module, enabled) VALUES ('leaving', true)")
        .await;
    seed.exec("UPDATE leaving_switch SET enabled = true, since = '2020-01-01'")
        .await;
    for (n, answer, day) in [
        (0, "price", "2026-03-05"),
        (1, "price", "2026-03-06"),
        (2, "later", "2026-03-06"),
        (3, "", "2026-03-07"),
        (4, "price", "2026-02-07"),
    ] {
        let client = seed.client(utc(2026, 1, 4, 10), "bot", None).await;
        let subscription = seed
            .scalar(&format!(
                "INSERT INTO subscriptions (client_id, kind, expire_at) VALUES ({client}, 'paid', '{day}') RETURNING id"
            ))
            .await;
        let answer = if answer.is_empty() {
            "NULL".to_string()
        } else {
            format!("'{answer}'")
        };
        seed.exec(&format!(
            "INSERT INTO broadcast_recipients (broadcast_id, client_id, channel, chat_id, state, done_at) \
             VALUES ({batch}, {client}, 'bot', {n} + 5000, 'sent', '{day} 10:00+00')"
        ))
        .await;
        seed.exec(&format!(
            "INSERT INTO leaving_asks (client_id, subscription_id, broadcast_id, ended_at, queued_at, answer, answer_title, answered_at) \
             VALUES ({client}, {subscription}, {batch}, '{day}', '{day} 10:00+00', {answer}, {answer}, \
               CASE WHEN {answer}::text IS NOT NULL THEN '{day} 11:00+00'::timestamptz END)"
        ))
        .await;
    }
    let r = ctx_report(&db.store, "retention", query()).await;
    let m = metric(&r, "leaving");
    assert_eq!((m.value, m.prev), (Some(3.0), Some(1.0)));
    assert_eq!(m.note.as_deref(), Some("из 4 спрошенных"));
    let Detail::Series { breakdowns, .. } = &m.detail else {
        panic!("ожидался график");
    };
    let answers: Vec<_> = breakdowns[0]
        .rows
        .iter()
        .take(3)
        .map(|r| (r.label.as_str(), r.value))
        .collect();
    assert_eq!(
        answers,
        [
            ("Дорого", 2.0),
            ("Пока не нужен", 1.0),
            ("Плохо работает", 0.0)
        ]
    );
    assert_eq!(breakdowns[0].total.map(|t| t.value), Some(3.0));
    assert_eq!(breakdowns[1].rows[0].label, "Без тарифа");
    assert_eq!(breakdowns.len(), 2);
    db.cleanup().await;
}
