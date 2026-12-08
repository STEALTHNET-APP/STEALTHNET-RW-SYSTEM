use super::{Alert, AlertsUpdate, OUTBOX_APART_KEY, OUTBOX_KEY, RouteInput};
use crate::checkout::testkit::*;
use crate::fulfillment::FulfillmentOutcome;
use crate::services::Services;
use sn_domain::alerts::{APART_KEY, AlertKind, SETTING_KEY};
use sn_domain::format;
use sn_domain::ids::{AdminId, ClientId, OrderId};
use sn_domain::traffic::{GIB, TrafficPolicy, TrafficReset};
use sn_modules::Module;
use sn_modules::catalog::options::OptionsModule;
use sn_store::Db;
use std::sync::Arc;

async fn settle(services: &Services) {
    let mut conn = services.store().conn().await.unwrap();
    sqlx::query("UPDATE domain_events SET occurred_at = occurred_at - interval '1 minute'")
        .execute(conn.conn())
        .await
        .unwrap();
}

async fn collected(services: &Services, kind: AlertKind) -> Vec<Alert> {
    settle(services).await;
    services
        .alerts()
        .collect()
        .await
        .unwrap()
        .into_iter()
        .filter(|alert| alert.kind == kind)
        .collect()
}

async fn owner(services: &Services) -> AdminId {
    services
        .auth()
        .upsert_owner("owner@example.com", "очень-надёжный-пароль")
        .await
        .unwrap()
        .0
}

async fn route(services: &Services, kind: AlertKind, on: bool) {
    let admin = owner(services).await;
    services
        .alerts()
        .update(
            &AlertsUpdate {
                routes: vec![RouteInput {
                    kind,
                    on,
                    topic: None,
                }],
            },
            admin,
        )
        .await
        .unwrap();
}

async fn setting(services: &Services, key: &str) -> Option<serde_json::Value> {
    let mut conn = services.store().conn().await.unwrap();
    conn.settings().get(key).await.unwrap()
}

async fn trial(kit: &Kit, client_id: ClientId, variant: Option<u32>) -> OrderId {
    let order_id = kit
        .services
        .checkout()
        .start_trial(client_id, variant)
        .await
        .unwrap();
    let outcome = kit.services.fulfillment().run(order_id).await.unwrap();
    assert!(
        matches!(outcome, FulfillmentOutcome::Done { .. }),
        "{outcome:?}"
    );
    order_id
}

async fn until(kit: &Kit, order_id: OrderId) -> String {
    let order = order(&kit.services, order_id).await;
    let at = subscription(&kit.services, &order)
        .await
        .mirror
        .expire_at
        .unwrap()
        .with_timezone(&kit.services.settings().remna_offset());
    format!("до {} в {}", at.format("%d.%m"), at.format("%H:%M"))
}

fn link(id: ClientId) -> String {
    format!("<a href=\"{PUBLIC_URL}/admin/clients/{0}\">№{0}</a>", id.0)
}

#[tokio::test]
async fn пробные_периоды_приходят_строкой_только_когда_оператор_включит() {
    let Some(kit) = kit().await else { return };
    let services = &kit.services;
    let mut short = trial_variant(1, "", true, 3, 1, &[9]);
    short.traffic = TrafficPolicy {
        limit_bytes: Some(5 * GIB),
        reset: TrafficReset::NoReset,
    };
    let week = trial_variant(2, "Неделя", true, 7, 2, &[9]);
    set_trial_variants(&kit, vec![short, week]).await;
    assert!(services.alerts().kinds().contains(&AlertKind::Trials));
    let view = services.alerts().view().await.unwrap();
    let shown = view
        .kinds
        .iter()
        .find(|k| k.kind == AlertKind::Trials)
        .unwrap();
    assert!(!shown.on);
    assert_eq!(shown.topic.as_deref(), Some("Пробные периоды"));

    assert!(collected(services, AlertKind::Trials).await.is_empty());
    let quiet = client(services, 7_001).await;
    trial(&kit, quiet, Some(1)).await;
    assert!(collected(services, AlertKind::Trials).await.is_empty());

    route(services, AlertKind::Trials, true).await;
    assert!(collected(services, AlertKind::Trials).await.is_empty());
    let saved = setting(services, SETTING_KEY).await.unwrap();
    assert!(saved["routes"].get("trials").is_none(), "{saved}");
    let apart = setting(services, APART_KEY).await.unwrap();
    assert_eq!(apart["trials"]["on"], true);

    let first = client(services, 7_002).await;
    let second = client(services, 7_003).await;
    let first_order = trial(&kit, first, Some(1)).await;
    let second_order = trial(&kit, second, Some(2)).await;
    let alerts = collected(services, AlertKind::Trials).await;
    assert_eq!(alerts.len(), 1, "{alerts:?}");
    let lines: Vec<&str> = alerts[0].html.lines().collect();
    assert_eq!(lines[0], "<b>Пробные периоды: 2</b>");
    assert_eq!(lines.len(), 3, "{lines:?}");
    assert_eq!(
        lines[1],
        format!(
            "Алексей (@user7002) · {} · 3\u{a0}дня · {} · 1\u{a0}устройство · {}",
            link(first),
            format::traffic(5 * GIB),
            until(&kit, first_order).await
        )
    );
    assert_eq!(
        lines[2],
        format!(
            "Алексей (@user7003) · {} · «Неделя» · 7\u{a0}дней · без лимита · 2\u{a0}устройства · {}",
            link(second),
            until(&kit, second_order).await
        )
    );
    assert_eq!(alerts[0].path, "/admin/clients");
    assert!(collected(services, AlertKind::Trials).await.is_empty());

    let single = client(services, 7_004).await;
    trial(&kit, single, Some(2)).await;
    let alerts = collected(services, AlertKind::Trials).await;
    assert_eq!(alerts.len(), 1);
    assert_eq!(alerts[0].html.lines().count(), 2);
    assert_eq!(alerts[0].path, format!("/admin/clients/{}", single.0));

    route(services, AlertKind::Trials, false).await;
    assert!(
        !services
            .alerts()
            .config()
            .await
            .unwrap()
            .route(AlertKind::Trials)
            .on
    );
    kit.db.cleanup().await;
}

#[tokio::test]
async fn без_пробного_периода_вид_не_показывается() {
    let Some(kit) = kit().await else { return };
    let services = &kit.services;
    set_trial_variants(&kit, vec![trial_variant(1, "", true, 3, 1, &[9])]).await;
    assert!(services.alerts().kinds().contains(&AlertKind::Trials));
    {
        let mut conn = services.store().conn().await.unwrap();
        conn.settings()
            .set_as(
                sn_domain::settings::keys::TRIAL,
                &sn_domain::settings::TrialSettings::default(),
                None,
            )
            .await
            .unwrap();
    }
    services.reload().await.unwrap();
    assert!(!services.alerts().kinds().contains(&AlertKind::Trials));
    let view = services.alerts().view().await.unwrap();
    assert!(view.kinds.iter().all(|k| k.kind != AlertKind::Trials));
    kit.db.cleanup().await;
}

#[tokio::test]
async fn продление_показывает_доп_устройства_а_оплата_с_баланса_остаток() {
    let Some(kit) = kit_with(vec![Arc::new(OptionsModule) as Arc<dyn Module>]).await else {
        return;
    };
    let services = &kit.services;
    let tariff = standard(services).await;
    let client_id = client(services, 7_101).await;
    let sub = provision(&kit, client_id, &tariff, 30).await;
    assert!(collected(services, AlertKind::Sales).await.is_empty());

    let mut renewal = cart(&tariff, 30, Some(&sub));
    renewal.extra_devices = 2;
    buy_with_balance(services, client_id, renewal).await;
    let left = balance(services, client_id).await;
    let alerts = collected(services, AlertKind::Sales).await;
    assert_eq!(alerts.len(), 1, "{alerts:?}");
    let lines: Vec<&str> = alerts[0].html.lines().collect();
    assert_eq!(lines[0], "<b>Новые оплаты: 1</b>");
    assert!(
        lines[1].contains(&format!(
            "· продление «{}» на 1\u{a0}месяц + 2\u{a0}доп. устройства ·",
            tariff.name
        )),
        "{}",
        lines[1]
    );
    assert!(
        lines[1].ends_with(&format!(
            "· Баланс · остаток {}",
            format::money(sn_domain::money::Money::new(
                left,
                sn_domain::money::Currency::Usd
            ))
        )),
        "{}",
        lines[1]
    );

    let paying = client(services, 7_102).await;
    let invoice = services
        .checkout()
        .start(
            paying,
            &crate::checkout::CheckoutRequest {
                cart: cart(&tariff, 30, None),
                provider: TEST_PAY.into(),
                method: None,
                channel: crate::checkout::Channel::Cabinet,
                return_url: None,
            },
        )
        .await
        .unwrap();
    let crate::checkout::CheckoutResult::Redirect { payment_id, .. } = invoice else {
        panic!("{invoice:?}");
    };
    credit(services, paying, 5_000).await;
    let payment = {
        let mut conn = services.store().conn().await.unwrap();
        conn.payments().by_public_id(payment_id).await.unwrap()
    };
    services
        .admin()
        .mark_paid(
            payment.id,
            &crate::admin::MarkPaidRequest::default(),
            owner(services).await,
        )
        .await
        .unwrap();
    let alerts = collected(services, AlertKind::Sales).await;
    assert_eq!(alerts.len(), 1, "{alerts:?}");
    assert!(!alerts[0].html.contains("остаток"), "{}", alerts[0].html);
    kit.db.cleanup().await;
}

#[derive(Debug, serde::Deserialize)]
#[allow(dead_code)]
struct AlertBefore {
    kind: KindBefore,
    html: String,
    path: String,
}

#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
enum KindBefore {
    Support,
    Orders,
    Stars,
    Refunds,
    Withdrawals,
    Payments,
    Traffic,
    Nodes,
    Clients,
    Sales,
    Security,
    Sync,
    Backups,
    Bot,
    Proxy,
    Captcha,
}

#[tokio::test]
async fn очередь_неотправленного_читается_прошлой_версией() {
    let Some(kit) = kit().await else { return };
    let alerts = kit.services.alerts();
    let queued = vec![
        Alert {
            kind: AlertKind::Sales,
            html: "оплата".into(),
            path: "/admin/money".into(),
        },
        Alert {
            kind: AlertKind::Trials,
            html: "пробный".into(),
            path: "/admin/clients".into(),
        },
    ];
    alerts.keep_pending(&queued).await.unwrap();
    let state = |key: &'static str| {
        let services = &kit.services;
        async move {
            let mut conn = services.store().conn().await.unwrap();
            conn.bot_state().get(key).await.unwrap()
        }
    };
    let before: Vec<AlertBefore> =
        serde_json::from_value(state(OUTBOX_KEY).await.unwrap()).unwrap();
    assert_eq!(before.len(), 1);
    assert!(matches!(before[0].kind, KindBefore::Sales));
    let mut back = alerts.pending().await.unwrap();
    back.sort_by_key(|alert| alert.kind);
    assert_eq!(back, queued);

    alerts.keep_pending(&queued[..1]).await.unwrap();
    assert_eq!(alerts.pending().await.unwrap(), queued[..1].to_vec());
    assert!(
        state(OUTBOX_APART_KEY)
            .await
            .is_none_or(|value| value.is_null())
    );
    {
        let mut conn = kit.services.store().conn().await.unwrap();
        conn.bot_state()
            .set(
                OUTBOX_KEY,
                &serde_json::json!([
                    {"kind": "будущий", "html": "x", "path": "/"},
                    {"kind": "sales", "html": "оплата", "path": "/admin/money"}
                ]),
            )
            .await
            .unwrap();
    }
    assert_eq!(alerts.pending().await.unwrap(), queued[..1].to_vec());
    kit.db.cleanup().await;
}
