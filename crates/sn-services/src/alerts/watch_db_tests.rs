use super::{Alert, AlertsUpdate, RevenueBelow, RouteInput};
use crate::checkout::testkit::*;
use crate::clock::FixedClock;
use crate::services::Services;
use chrono::{DateTime, Duration, TimeZone, Utc};
use sn_domain::alerts::AlertKind;
use sn_domain::ids::AdminId;
use sn_domain::settings::keys;
use sn_store::Db;
use std::sync::Arc;

const REASON: &str = "Счёт не выставлен: платёжная система ответила ошибкой HTTP 502";

fn noon() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 9, 12, 0, 0).unwrap()
}

async fn admin(services: &Services) -> AdminId {
    services
        .auth()
        .upsert_owner("owner@example.com", "очень-надёжный-пароль")
        .await
        .unwrap()
        .0
}

async fn switch(services: &Services, kind: AlertKind, on: bool) {
    let admin = admin(services).await;
    let update = AlertsUpdate {
        routes: vec![RouteInput {
            kind,
            on,
            topic: None,
        }],
    };
    services.alerts().update(&update, admin).await.unwrap();
}

struct Pay<'a> {
    client: i64,
    provider: &'a str,
    at: DateTime<Utc>,
    paid: bool,
    reason: Option<&'a str>,
    minor: i64,
}

async fn pay(services: &Services, one: Pay<'_>) {
    let mut conn = services.store().conn().await.unwrap();
    let order: i64 = sqlx::query_scalar(
        "INSERT INTO orders (client_id, kind, intent, quote, currency, total_minor, created_at) \
         VALUES ($1, 'renewal', '{}', '{}', 'USD', $2, $3) RETURNING id",
    )
    .bind(one.client)
    .bind(one.minor)
    .bind(one.at)
    .fetch_one(conn.conn())
    .await
    .unwrap();
    let status = match (one.paid, one.reason) {
        (true, _) => "paid",
        (false, Some(_)) => "failed",
        (false, None) => "pending",
    };
    sqlx::query(
        "INSERT INTO payments (order_id, client_id, provider, amount_minor, currency, status, failure_reason, \
           pay_url, created_at, paid_at) VALUES ($1, $2, $3, $4, 'USD', $5, $6, $7, $8, $9)",
    )
    .bind(order)
    .bind(one.client)
    .bind(one.provider)
    .bind(one.minor)
    .bind(status)
    .bind(one.reason)
    .bind(one.reason.is_none().then_some("https://pay.example.com/1"))
    .bind(one.at)
    .bind(one.paid.then_some(one.at + Duration::minutes(2)))
    .execute(conn.conn())
    .await
    .unwrap();
}

async fn attempt(services: &Services, client: i64, at: DateTime<Utc>, paid: bool, bad: bool) {
    pay(
        services,
        Pay {
            client,
            provider: "cryptopay",
            at,
            paid,
            reason: bad.then_some(REASON),
            minor: 500,
        },
    )
    .await;
}

async fn people(services: &Services, n: i64) -> Vec<i64> {
    let mut out = Vec::new();
    for i in 0..n {
        out.push(client(services, 70_000 + i).await.0);
    }
    out
}

async fn down(services: &Services) -> Vec<Alert> {
    let config = services.alerts().config().await.unwrap();
    services.alerts().payments_down(&config).await.unwrap()
}

async fn low(services: &Services) -> Vec<Alert> {
    let config = services.alerts().config().await.unwrap();
    services.alerts().revenue_low(&config).await.unwrap()
}

async fn broken(services: &Services, who: &[i64]) {
    attempt(services, who[0], noon() - Duration::days(3), true, false).await;
    for (i, minutes) in [40, 30, 20].into_iter().enumerate() {
        let at = noon() - Duration::minutes(minutes);
        attempt(services, who[i + 1], at, false, true).await;
    }
}

async fn outages(services: &Services) -> Vec<(String, bool)> {
    let mut conn = services.store().conn().await.unwrap();
    sqlx::query_as("SELECT provider, ended_at IS NULL FROM payment_outages ORDER BY id")
        .fetch_all(conn.conn())
        .await
        .unwrap()
}

#[tokio::test]
async fn новые_уведомления_выключены_пока_оператор_не_включит() {
    let clock = Arc::new(FixedClock::new(noon()));
    let Some(kit) = kit_clocked(Vec::new(), clock).await else {
        return;
    };
    let services = &kit.services;
    let who = people(services, 4).await;
    broken(services, &who).await;
    let view = services.alerts().view().await.unwrap();
    for kind in [AlertKind::PaymentsDown, AlertKind::RevenueLow] {
        assert!(!view.kinds.iter().find(|k| k.kind == kind).unwrap().on);
    }
    assert_eq!(view.revenue_below, RevenueBelow::Half);
    assert!(services.alerts().collect().await.unwrap().is_empty());
    assert!(outages(services).await.is_empty());
    services
        .alerts()
        .set_revenue_below(RevenueBelow::Third, admin(services).await)
        .await
        .unwrap();
    let view = services.alerts().view().await.unwrap();
    assert_eq!(view.revenue_below, RevenueBelow::Third);
}

#[tokio::test]
async fn о_сбое_платёжки_одно_сообщение_и_одно_о_восстановлении() {
    let clock = Arc::new(FixedClock::new(noon()));
    let Some(kit) = kit_clocked(Vec::new(), clock.clone()).await else {
        return;
    };
    let services = &kit.services;
    switch(services, AlertKind::PaymentsDown, true).await;
    let who = people(services, 6).await;
    broken(services, &who).await;
    let got = down(services).await;
    assert_eq!(got.len(), 1, "{got:?}");
    assert!(
        got[0].html.contains("счёт не выставляется"),
        "{}",
        got[0].html
    );
    assert!(got[0].html.contains("HTTP 502"));
    for minutes in 1..5 {
        clock.set(noon() + Duration::minutes(minutes * 10));
        attempt(
            services,
            who[4],
            noon() + Duration::minutes(minutes * 10 - 1),
            false,
            true,
        )
        .await;
        assert!(down(services).await.is_empty());
    }
    for minutes in [60, 65] {
        attempt(
            services,
            who[5],
            noon() + Duration::minutes(minutes),
            false,
            false,
        )
        .await;
    }
    clock.set(noon() + Duration::minutes(66));
    let got = down(services).await;
    assert_eq!(got.len(), 1, "{got:?}");
    assert!(
        got[0].html.contains("снова принимает оплаты"),
        "{}",
        got[0].html
    );
    assert!(
        got[0].html.contains("1 ч 40 мин, не выставлено: 7"),
        "{}",
        got[0].html
    );
    assert!(down(services).await.is_empty());
    assert_eq!(
        outages(services).await,
        vec![("cryptopay".to_string(), false)]
    );
}

#[tokio::test]
async fn два_процесса_сразу_шлют_одно_сообщение() {
    let clock = Arc::new(FixedClock::new(noon()));
    let Some(kit) = kit_clocked(Vec::new(), clock).await else {
        return;
    };
    let services = &kit.services;
    switch(services, AlertKind::PaymentsDown, true).await;
    let who = people(services, 4).await;
    broken(services, &who).await;
    let (a, b, c) = tokio::join!(down(services), down(services), down(services));
    let after = down(services).await;
    assert_eq!(a.len() + b.len() + c.len() + after.len(), 1);
}

#[tokio::test]
async fn новая_выключенная_и_чужая_платёжка_молчит() {
    let clock = Arc::new(FixedClock::new(noon()));
    let Some(kit) = kit_clocked(Vec::new(), clock).await else {
        return;
    };
    let services = &kit.services;
    switch(services, AlertKind::PaymentsDown, true).await;
    let who = people(services, 4).await;
    for (i, minutes) in [40, 30, 20].into_iter().enumerate() {
        let at = noon() - Duration::minutes(minutes);
        attempt(services, who[i], at, false, true).await;
    }
    assert!(down(services).await.is_empty());
    attempt(services, who[0], noon() - Duration::days(3), true, false).await;
    {
        let mut conn = services.store().conn().await.unwrap();
        conn.settings()
            .set(
                &keys::provider("cryptopay"),
                &serde_json::json!({"enabled": false}),
                None,
            )
            .await
            .unwrap();
    }
    services.reload().await.unwrap();
    assert!(down(services).await.is_empty());
    {
        let mut conn = services.store().conn().await.unwrap();
        conn.settings()
            .set(
                &keys::provider("cryptopay"),
                &serde_json::json!({"enabled": true}),
                None,
            )
            .await
            .unwrap();
    }
    services.reload().await.unwrap();
    assert_eq!(down(services).await.len(), 1);
    switch(services, AlertKind::PaymentsDown, false).await;
    assert!(down(services).await.is_empty());
    assert!(outages(services).await.iter().all(|(_, open)| !open));
}

#[tokio::test]
async fn счета_без_оплат_сравниваются_с_обычными_и_переезд_не_мешает() {
    let clock = Arc::new(FixedClock::new(noon()));
    let Some(kit) = kit_clocked(Vec::new(), clock).await else {
        return;
    };
    let services = &kit.services;
    switch(services, AlertKind::PaymentsDown, true).await;
    let who = people(services, 30).await;
    for (i, id) in who.iter().enumerate() {
        let at = noon() - Duration::hours(3) + Duration::minutes(i as i64);
        attempt(services, *id, at, false, false).await;
    }
    for (i, id) in who.iter().enumerate() {
        let at = noon() - Duration::days(10 + i as i64 % 5);
        attempt(services, *id, at, true, false).await;
    }
    {
        let mut conn = services.store().conn().await.unwrap();
        sqlx::query(
            "UPDATE payments SET provider_payload = '{\"imported\": {}}' WHERE paid_at IS NOT NULL",
        )
        .execute(conn.conn())
        .await
        .unwrap();
    }
    assert!(down(services).await.is_empty());
    {
        let mut conn = services.store().conn().await.unwrap();
        sqlx::query("UPDATE payments SET provider_payload = '{}'")
            .execute(conn.conn())
            .await
            .unwrap();
    }
    let got = down(services).await;
    assert_eq!(got.len(), 1);
    assert!(
        got[0].html.contains("счета создаются, оплат нет"),
        "{}",
        got[0].html
    );
}

#[tokio::test]
async fn выручка_ниже_обычной_один_раз_за_день() {
    let clock = Arc::new(FixedClock::new(noon()));
    let Some(kit) = kit_clocked(Vec::new(), clock.clone()).await else {
        return;
    };
    let services = &kit.services;
    switch(services, AlertKind::RevenueLow, true).await;
    let who = people(services, 3).await;
    for back in 1..=28 {
        for n in 0..12 {
            pay(
                services,
                Pay {
                    client: who[n % 3],
                    provider: if n % 4 == 0 { "test" } else { "cryptopay" },
                    at: noon() - Duration::days(back) - Duration::minutes(20 * n as i64 + 5),
                    paid: true,
                    reason: None,
                    minor: 1000,
                },
            )
            .await;
        }
        pay(
            services,
            Pay {
                client: who[0],
                provider: "cryptopay",
                at: noon() - Duration::days(back) + Duration::hours(6),
                paid: true,
                reason: None,
                minor: 900_000,
            },
        )
        .await;
    }
    attempt(services, who[0], noon() - Duration::hours(1), true, false).await;
    clock.set(noon() - Duration::hours(8));
    assert!(low(services).await.is_empty());
    clock.set(noon());
    let (a, b) = tokio::join!(low(services), low(services));
    let got: Vec<Alert> = a.into_iter().chain(b).collect();
    assert_eq!(got.len(), 1, "{got:?}");
    assert_eq!(
        got[0].html.lines().take(2).collect::<Vec<_>>().join("\n"),
        "<b>Выручка ниже обычной</b>\nК 12:00 пришло $5, обычно к этому часу — около $120"
    );
    for hours in 1..8 {
        clock.set(noon() + Duration::hours(hours));
        assert!(low(services).await.is_empty());
    }
    {
        let mut conn = services.store().conn().await.unwrap();
        conn.settings()
            .set(keys::REMNA_UTC_OFFSET, &serde_json::json!(600), None)
            .await
            .unwrap();
    }
    services.reload().await.unwrap();
    clock.set(noon() + Duration::hours(4));
    assert!(low(services).await.is_empty());
}
