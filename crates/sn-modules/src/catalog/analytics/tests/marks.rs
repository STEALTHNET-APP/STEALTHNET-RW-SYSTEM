use super::super::marks::{
    Change, Dates, Mark, MarkKind, Marks, Spec, marks, node_marks, price_text, promotion_change,
    promotion_marks, rule_marks,
};
use super::super::nodes::Outage;
use super::{Seed, day, msk, now, owner, principal, titles, utc};
use chrono::{Duration, NaiveDateTime};
use serde_json::json;
use sn_domain::access::{AdminRole, Permission};
use sn_domain::format::group_digits;
use std::collections::HashMap;

const NB: char = '\u{a0}';

fn texts(marks: &[Mark]) -> Vec<String> {
    marks
        .iter()
        .map(|m| format!("{} {}", m.day.format("%d.%m"), m.text))
        .collect()
}

fn naive(d: u32, h: u32) -> NaiveDateTime {
    day(2026, 4, d).and_hms_opt(h, 0, 0).unwrap()
}

fn spec(from: u32, to: u32, enabled: bool) -> Option<Spec> {
    Some(Spec {
        name: "Весна".into(),
        percent: 20,
        starts: naive(from, 10),
        ends: naive(to, 10),
        enabled,
    })
}

fn outage(name: &str, from: chrono::DateTime<chrono::Utc>, minutes: Option<i64>) -> Outage {
    Outage {
        node: name.to_lowercase(),
        name: name.into(),
        started_at: from,
        ended_at: minutes.map(|m| from + Duration::minutes(m)),
    }
}

#[test]
fn короткие_простои_не_отмечаются_а_общая_авария_одна() {
    let found = node_marks(
        &[
            outage("DE-1", utc(2026, 4, 2, 10), Some(14)),
            outage("DE-1", utc(2026, 4, 3, 10), Some(40)),
            outage("DE-1", utc(2026, 4, 5, 10), Some(50)),
            outage("NL-1", utc(2026, 4, 5, 10), Some(130)),
            outage("FI-1", utc(2026, 4, 5, 11), Some(20)),
            outage("PL-1", utc(2026, 4, 5, 11), Some(20)),
            outage("DE-1", utc(2026, 4, 14, 22), None),
        ],
        msk(),
        now(),
    );
    assert_eq!(
        texts(&found),
        vec![
            format!("03.04 Нода DE-1 не работала 40{NB}мин"),
            format!(
                "05.04 Не работали 4{NB}ноды: DE-1, FI-1, NL-1 и ещё 1. Дольше всего — 2{NB}ч{NB}10{NB}мин"
            ),
            format!("15.04 Нода DE-1 не работает, уже 14{NB}ч"),
        ]
    );
}

#[test]
fn акция_отмечается_когда_действовала_на_самом_деле() {
    let now = naive(15, 12);
    let says = |changes: &[Change]| texts(&promotion_marks(changes, now));
    let both = vec![
        format!("05.04 Началась акция «Весна»: −20{NB}%"),
        "10.04 Закончилась акция «Весна»".to_string(),
    ];
    assert_eq!(says(&[(naive(1, 9), spec(5, 10, true))]), both);
    assert_eq!(
        says(&[
            (naive(1, 9), spec(5, 10, true)),
            (naive(6, 9), spec(5, 10, true))
        ]),
        both
    );
    assert_eq!(
        says(&[(naive(1, 9), spec(5, 20, true)), (naive(10, 9), None)]),
        both
    );
    assert_eq!(
        says(&[
            (naive(1, 9), spec(5, 20, false)),
            (naive(12, 9), spec(5, 20, true))
        ]),
        vec![format!("12.04 Началась акция «Весна»: −20{NB}%")]
    );
    assert!(says(&[(naive(1, 9), spec(20, 25, true))]).is_empty());
    let details = json!({
        "name": "Весна", "percent": 20, "enabled": true,
        "starts_at": "05.04.2026 10:00 (UTC+3)", "ends_at": "10.04.2026 10:00 (UTC+3)",
    });
    assert_eq!(
        promotion_change("tariff.promotion_created", naive(1, 9), &details),
        Some((naive(1, 9), spec(5, 10, true)))
    );
}

#[test]
fn авторассылка_отмечается_только_при_включении_и_выключении() {
    let at = |d: u32| utc(2026, 4, d, 9);
    let event = |id: i64, d: u32, action: &str, details| (id, action.to_string(), at(d), details);
    let events = vec![
        event(1, 1, "broadcast.auto_created", json!({"enabled": false})),
        event(1, 2, "broadcast.auto_updated", json!({"enabled": false})),
        event(1, 3, "broadcast.auto_enabled", json!({})),
        event(1, 4, "broadcast.auto_updated", json!({"enabled": true})),
        event(1, 5, "broadcast.auto_deleted", json!({"stopped": 0})),
        event(2, 6, "broadcast.auto_updated", json!({"enabled": true})),
        event(2, 7, "broadcast.auto_disabled", json!({})),
    ];
    let titles = HashMap::from([(1, "Подписка скоро закончится".to_string())]);
    assert_eq!(
        texts(&rule_marks(&events, &titles, msk())),
        vec![
            "03.04 Включена авторассылка «Подписка скоро закончится»",
            "05.04 Выключена авторассылка «Подписка скоро закончится»",
            "07.04 Выключена авторассылка №2",
        ]
    );
}

#[test]
fn цена_отмечается_только_когда_изменилась_она() {
    assert_eq!(price_text(&json!({"name": "Плюс"})), None);
    assert_eq!(
        price_text(&json!({
            "name": "Плюс",
            "from": {"prices": "299 ₽ за 30 дней"},
            "to": {"prices": "349 ₽ за 30 дней"},
        }))
        .unwrap(),
        "Цена тарифа «Плюс»: было 299 ₽ за 30 дней, стало 349 ₽ за 30 дней"
    );
}

async fn found(seed: &Seed, can: &dyn Fn(Permission) -> bool) -> Marks {
    let mut conn = seed.store.conn().await.unwrap();
    let dates = Dates {
        from: day(2026, 4, 1),
        to: day(2026, 4, 15),
    };
    marks(&mut conn, &titles(), can, dates, now())
        .await
        .unwrap()
}

#[tokio::test]
async fn отметки_собираются_по_правам() {
    let Some(db) = sn_store::testing::test_store().await else {
        return;
    };
    let seed = Seed {
        store: db.store.clone(),
    };
    for sql in [
        "INSERT INTO settings (key, value) VALUES ('remnawave.utc_offset_minutes', '180') ON CONFLICT (key) DO UPDATE SET value = '180'",
        "INSERT INTO analytics_marks (day, text) VALUES ('2026-04-03', 'Реклама у блогера'), ('2026-05-03', 'Не тот месяц')",
        "INSERT INTO payment_outages (provider, sign, started_at, alerted_at, ended_at) VALUES \
           ('yookassa', 'invoice', '2026-04-04 22:30Z', '2026-04-04 22:40Z', '2026-04-04 23:30Z')",
        "INSERT INTO broadcasts (text, audience, status, started_at, total) VALUES \
           ('a', '{\"kind\": \"active\"}', 'done', '2026-04-06 09:00Z', 1200), \
           ('b', '{\"kind\": \"all\"}', 'draft', NULL, 0)",
        "INSERT INTO broadcasts (text, audience, channel, status, started_at, on_site, site_total) VALUES \
           ('c', '{\"kind\": \"all\"}', 'site', 'done', '2026-04-02 09:00Z', true, 2)",
        "INSERT INTO audit_log (actor_kind, action, entity_kind, entity_id, details, created_at) VALUES \
           ('admin', 'tariff.update', 'tariff', 1, '{\"name\": \"Плюс\"}', '2026-04-07 09:00Z'), \
           ('admin', 'tariff.update', 'tariff', 1, \
             '{\"name\": \"Плюс\", \"from\": {\"prices\": \"299\"}, \"to\": {\"prices\": \"349\"}}', '2026-04-08 09:00Z')",
        "INSERT INTO remna_events (body_sha256, scope, event, subject_kind, subject_id, payload, occurred_at) VALUES \
           (decode(repeat('a1', 32), 'hex'), 'node', 'node.connection_lost', 'node', 'n1', '{\"data\": {\"name\": \"DE-1\"}}', '2026-04-09 09:00Z'), \
           (decode(repeat('a2', 32), 'hex'), 'node', 'node.connection_restored', 'node', 'n1', '{\"data\": {\"name\": \"DE-1\"}}', '2026-04-09 10:00Z')",
    ] {
        seed.exec(sql).await;
    }
    let boss = owner();
    let all = found(&seed, &|p| boss.can(p)).await;
    assert!(all.can_edit);
    assert_eq!(
        all.marks.iter().map(|m| m.kind).collect::<Vec<_>>(),
        vec![
            MarkKind::Nodes,
            MarkKind::Price,
            MarkKind::Broadcast,
            MarkKind::Payments,
            MarkKind::Own,
            MarkKind::Broadcast,
        ]
    );
    assert_eq!(
        texts(&all.marks),
        vec![
            format!("09.04 Нода DE-1 не работала 1{NB}ч"),
            "08.04 Цена тарифа «Плюс»: было 299, стало 349".to_string(),
            format!(
                "06.04 Рассылка на {}{NB}получателей: с активной подпиской",
                group_digits(1200)
            ),
            format!("05.04 Сбой оплат через ЮKassa: 1{NB}ч"),
            "03.04 Реклама у блогера".to_string(),
            format!("02.04 Рассылка на сайте, 2{NB}клиента: все клиенты"),
        ]
    );
    let money = principal(AdminRole::Custom, None, &[Permission::Money]);
    let got = found(&seed, &|p| money.can(p)).await;
    assert_eq!(
        got.marks.iter().map(|m| m.kind).collect::<Vec<_>>(),
        vec![MarkKind::Payments, MarkKind::Own]
    );
    let infra = principal(AdminRole::Custom, None, &[Permission::Infrastructure]);
    let got = found(&seed, &|p| infra.can(p)).await;
    assert!(!got.can_edit);
    assert_eq!(
        got.marks.iter().map(|m| m.kind).collect::<Vec<_>>(),
        vec![MarkKind::Nodes]
    );
}
