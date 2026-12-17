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

#[test]
fn копейки_в_новых_оплатах_не_округляются() {
    use sn_domain::money::{Amount, Currency, Money};
    let rub = |minor| Money::new(minor, Currency::Rub);
    assert_eq!(
        crate::alerts::digest::rest_text(rub(41_650)),
        "остаток 416,50\u{a0}₽"
    );
    assert_eq!(
        crate::alerts::digest::rest_text(rub(41_600)),
        "остаток 416\u{a0}₽"
    );
    assert_eq!(
        crate::alerts::amount_text(Amount::from(rub(18_450))),
        "184,50\u{a0}₽"
    );
    assert_eq!(
        crate::alerts::amount_text(Amount::from(rub(19_900))),
        "199\u{a0}₽"
    );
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

async fn domain_notices(services: &Services, at: chrono::DateTime<chrono::Utc>) {
    let mut conn = services.store().conn().await.unwrap();
    for sql in [
        "DELETE FROM domain_targets",
        "DELETE FROM domain_registrations",
        "DELETE FROM domain_hidden",
    ] {
        sqlx::query(sql).execute(conn.conn()).await.unwrap();
    }
    let day = chrono::Duration::days(1);
    let targets = [
        (
            "vpn.example.com",
            "203.0.113.7",
            8443,
            r#"[{"origin":"host","detail":"DE-1"}]"#,
            "soon",
            at + day * 10,
            None,
            1,
            "worse",
            at,
        ),
        (
            "panel.example.com",
            "",
            443,
            r#"[{"origin":"panel"}]"#,
            "invalid",
            at + day * 200,
            Some("сертификат выдан на другие имена: other.example.com"),
            3,
            "worse",
            at,
        ),
        (
            "old.example.net",
            "",
            443,
            r#"[{"origin":"subscription","detail":"подписка Remnawave"}]"#,
            "ok",
            at + day * 80,
            None,
            0,
            "fixed",
            at,
        ),
        (
            "stale.example.org",
            "",
            443,
            "[]",
            "expired",
            at - day,
            None,
            3,
            "worse",
            at - chrono::Duration::hours(49),
        ),
        (
            "hidden.example.org",
            "",
            443,
            "[]",
            "expired",
            at - day,
            None,
            3,
            "worse",
            at,
        ),
    ];
    for (name, address, port, sources, state, until, problem, alerted, notice, notice_at) in targets
    {
        sqlx::query(
            "INSERT INTO domain_targets (name, address, port, tls, sources, seen_at, checked_at, \
             state, not_before, not_after, issuer, names, problem, alerted, notice, notice_at) \
             VALUES ($1, $2, $3, true, $4::jsonb, $5, $5, $6, $5 - interval '90 days', $7, \
             'Stand Test Root', '[]'::jsonb, $8, $9, $10, $11)",
        )
        .bind(name)
        .bind(address)
        .bind(port)
        .bind(sources)
        .bind(at)
        .bind(state)
        .bind(until)
        .bind(problem)
        .bind(alerted as i16)
        .bind(notice)
        .bind(notice_at)
        .execute(conn.conn())
        .await
        .unwrap();
    }
    sqlx::query(
        "INSERT INTO domain_registrations (domain, checked_at, state, expires_at, registrar, \
         source, alerted, notice, notice_at) \
         VALUES ('example.com', $1, 'expired', $2, 'Test <Registrar>', 'rdap', 3, 'worse', $1)",
    )
    .bind(at)
    .bind(at - day)
    .execute(conn.conn())
    .await
    .unwrap();
    sqlx::query("INSERT INTO domain_hidden (name, hidden_at) VALUES ('hidden.example.org', $1)")
        .bind(at)
        .execute(conn.conn())
        .await
        .unwrap();
}

async fn pending_domain_notices(services: &Services) -> i64 {
    let mut conn = services.store().conn().await.unwrap();
    sqlx::query_scalar(
        "SELECT (SELECT count(*) FROM domain_targets WHERE notice IS NOT NULL) \
         + (SELECT count(*) FROM domain_registrations WHERE notice IS NOT NULL)",
    )
    .fetch_one(conn.conn())
    .await
    .unwrap()
}

#[tokio::test]
async fn домены_и_сертификаты_только_с_включённым_модулем_и_по_одному_на_порог() {
    use chrono::TimeZone;
    use sn_domain::module::ModuleId;
    use sn_modules::catalog::domains::DomainsModule;
    let at = chrono::Utc.with_ymd_and_hms(2026, 12, 9, 9, 0, 0).unwrap();
    let clock = Arc::new(crate::FixedClock::new(at));
    let Some(kit) = kit_clocked(
        vec![Arc::new(DomainsModule) as Arc<dyn Module>],
        clock.clone(),
    )
    .await
    else {
        return;
    };
    let services = &kit.services;
    assert!(!services.modules().is_enabled(ModuleId::Domains));
    assert!(!services.alerts().kinds().contains(&AlertKind::Domains));
    let view = services.alerts().view().await.unwrap();
    assert!(view.kinds.iter().all(|k| k.kind != AlertKind::Domains));
    domain_notices(services, at).await;
    assert!(collected(services, AlertKind::Domains).await.is_empty());
    assert_eq!(pending_domain_notices(services).await, 6);

    let admin = owner(services).await;
    services
        .settings_ops()
        .toggle_module(ModuleId::Domains, true, admin)
        .await
        .unwrap();
    assert!(services.alerts().kinds().contains(&AlertKind::Domains));
    let view = services.alerts().view().await.unwrap();
    let shown = view
        .kinds
        .iter()
        .find(|k| k.kind == AlertKind::Domains)
        .unwrap();
    assert!(!shown.on);
    assert_eq!(shown.topic.as_deref(), Some("Домены"));
    assert!(collected(services, AlertKind::Domains).await.is_empty());
    assert_eq!(pending_domain_notices(services).await, 0);

    route(services, AlertKind::Domains, true).await;
    let apart = setting(services, APART_KEY).await.unwrap();
    assert_eq!(apart["domains"]["on"], true);
    domain_notices(services, at).await;
    let alerts = collected(services, AlertKind::Domains).await;
    let texts: Vec<&str> = alerts.iter().map(|a| a.html.as_str()).collect();
    assert_eq!(
        texts,
        [
            "<b>Регистрация домена example.com истекла</b>\nИстекла 08.12.2026\nРегистратор: Test &lt;Registrar&gt;",
            "<b>Сертификат panel.example.com не проходит проверку</b>\nДействует до 27.06.2027\nПричина: сертификат выдан на другие имена: other.example.com\nВыдан: Stand Test Root\nГде используется: панель, сайт и кабинет",
            "<b>Сертификат vpn.example.com закончится через 10 дней</b>\nДействует до 19.12.2026\nВыдан: Stand Test Root\nАдрес: 203.0.113.7:8443\nГде используется: хост «DE-1»",
            "Ещё 1 событие с доменами и сертификатами",
        ]
    );
    assert!(alerts.iter().all(|a| a.path == "/admin/infra/domains"));
    assert!(collected(services, AlertKind::Domains).await.is_empty());
    assert_eq!(pending_domain_notices(services).await, 0);

    domain_notices(services, at).await;
    {
        let mut conn = services.store().conn().await.unwrap();
        sqlx::query("DELETE FROM domain_targets WHERE name <> 'old.example.net'")
            .execute(conn.conn())
            .await
            .unwrap();
        sqlx::query("DELETE FROM domain_registrations")
            .execute(conn.conn())
            .await
            .unwrap();
    }
    let alerts = collected(services, AlertKind::Domains).await;
    assert_eq!(alerts.len(), 1);
    assert_eq!(
        alerts[0].html,
        "<b>Сертификат old.example.net снова в порядке</b>\nДействует до 27.02.2027\nВыдан: Stand Test Root\nГде используется: подписка Remnawave"
    );

    services
        .settings_ops()
        .toggle_module(ModuleId::Domains, false, admin)
        .await
        .unwrap();
    assert!(!services.alerts().kinds().contains(&AlertKind::Domains));
    domain_notices(services, at).await;
    assert!(collected(services, AlertKind::Domains).await.is_empty());
    assert_eq!(pending_domain_notices(services).await, 6);
    kit.db.cleanup().await;
}

fn server_notice(
    kind: sn_modules::catalog::servers::Kind,
    ended_minutes: Option<i64>,
) -> sn_modules::catalog::servers::ServerNotice {
    use chrono::{Duration, TimeZone};
    use sn_modules::catalog::servers::{Notice, ServerNotice};
    let since = chrono::Utc
        .with_ymd_and_hms(2026, 12, 10, 12, 3, 20)
        .unwrap();
    ServerNotice {
        notice: if ended_minutes.is_some() {
            Notice::Closed
        } else {
            Notice::Opened
        },
        server_id: 7,
        name: "Германия <1>".into(),
        node: true,
        kind,
        since,
        ended_at: ended_minutes.map(|n| since + Duration::minutes(n)),
        value: Some(97.4),
        usual: None,
        signs: Vec::new(),
    }
}

#[test]
fn тексты_о_серверах() {
    use chrono::{FixedOffset, TimeZone};
    use sn_modules::catalog::servers::{Kind, Sign};
    let offset = FixedOffset::east_opt(3 * 3600).unwrap();
    let now = chrono::Utc
        .with_ymd_and_hms(2026, 12, 10, 12, 20, 0)
        .unwrap();
    let text = |kind, ended| super::server_alert(&server_notice(kind, ended), offset, now).html;
    let nb = format::NBSP;
    for (kind, ended, expected) in [
        (
            Kind::Lost,
            None,
            "<b>Сервер Германия &lt;1&gt; не на связи</b>\nПоследние данные пришли в 15:03"
                .to_string(),
        ),
        (
            Kind::Cpu,
            None,
            format!(
                "<b>Сервер Германия &lt;1&gt; перегружен</b>\nПроцессор занят на 97{nb}%\nС 15:03"
            ),
        ),
        (
            Kind::Steal,
            None,
            format!(
                "<b>Серверу Германия &lt;1&gt; не хватает процессора</b>\nХостер забирает у него 97{nb}%\nС 15:03"
            ),
        ),
        (
            Kind::Memory,
            None,
            format!(
                "<b>На сервере Германия &lt;1&gt; кончается память</b>\nЗанято 97{nb}%\nС 15:03"
            ),
        ),
        (
            Kind::Disk,
            None,
            format!(
                "<b>На сервере Германия &lt;1&gt; кончается место на диске</b>\nЗанято 97{nb}%"
            ),
        ),
        (
            Kind::Lost,
            Some(37),
            "<b>Сервер Германия &lt;1&gt; снова на связи</b>\nДанных не было 37 минут".to_string(),
        ),
        (
            Kind::Attack,
            Some(61),
            "<b>Атака на сервер Германия &lt;1&gt; закончилась</b>\nДлилась 1 ч 1 мин".to_string(),
        ),
        (
            Kind::Cpu,
            Some(15),
            "<b>Сервер Германия &lt;1&gt; больше не перегружен</b>\nПроцессор был занят 15 минут"
                .to_string(),
        ),
        (
            Kind::Steal,
            Some(15),
            "<b>Серверу Германия &lt;1&gt; снова хватает процессора</b>\nНе хватало 15 минут"
                .to_string(),
        ),
        (
            Kind::Memory,
            Some(15),
            "<b>На сервере Германия &lt;1&gt; снова хватает памяти</b>".to_string(),
        ),
        (
            Kind::Disk,
            Some(15),
            "<b>На сервере Германия &lt;1&gt; снова хватает места на диске</b>".to_string(),
        ),
    ] {
        assert_eq!(text(kind, ended), expected);
    }
    let mut flood = server_notice(Kind::Attack, None);
    flood.value = Some(372_400.0);
    flood.usual = Some(41_260.0);
    flood.signs = vec![Sign::Cookies, Sign::Queue, Sign::Drops, Sign::Conntrack];
    let alert = super::server_alert(&flood, offset, now);
    assert_eq!(
        alert.html,
        "<b>Сервер Германия &lt;1&gt; под атакой</b>\n\
         372 тыс. пакетов в секунду, обычно до 41 тыс.\n\
         Признаки: сервер отбивает поддельные подключения (SYN cookies), очередь подключений переполнена, \
         сетевая карта теряет пакеты, таблица соединений почти заполнена\nС 15:03"
    );
    assert_eq!(alert.path, "/admin/infra/servers?server=7");
    flood.value = Some(9_000.0);
    flood.usual = None;
    flood.signs.clear();
    assert_eq!(
        super::server_alert(&flood, offset, now).html,
        "<b>Сервер Германия &lt;1&gt; под атакой</b>\n9 тыс. пакетов в секунду\nС 15:03"
    );
    for (value, expected) in [
        (0.0, "0"),
        (999.4, "999"),
        (999.6, "1 тыс."),
        (1_240.0, "1,2 тыс."),
        (9_949.0, "9,9 тыс."),
        (9_960.0, "10 тыс."),
        (999_900.0, "1000 тыс."),
        (1_260_000.0, "1,3 млн"),
    ] {
        assert_eq!(super::packets_text(value), expected);
    }
}

async fn server_incidents(services: &Services, at: chrono::DateTime<chrono::Utc>, count: i32) {
    let mut conn = services.store().conn().await.unwrap();
    sqlx::query("DELETE FROM agent_servers")
        .execute(conn.conn())
        .await
        .unwrap();
    sqlx::query(
        "WITH added AS ( \
             INSERT INTO agent_servers (name) \
             SELECT 'DE-' || n FROM generate_series(1, $2) n RETURNING id \
         ) \
         INSERT INTO agent_incidents (server_id, kind, since, seen_at, notice) \
         SELECT id, 'lost', $1 - interval '10 minutes', $1, 'opened' FROM added ORDER BY id",
    )
    .bind(at)
    .bind(count)
    .execute(conn.conn())
    .await
    .unwrap();
}

async fn pending_servers(services: &Services) -> i64 {
    let mut conn = services.store().conn().await.unwrap();
    sqlx::query_scalar("SELECT count(*) FROM agent_incidents WHERE notice IS NOT NULL")
        .fetch_one(conn.conn())
        .await
        .unwrap()
}

#[tokio::test]
async fn о_серверах_сообщаем_только_с_включённым_модулем_и_видом() {
    use chrono::TimeZone;
    use sn_domain::module::ModuleId;
    use sn_modules::catalog::servers::ServersModule;
    let at = chrono::Utc.with_ymd_and_hms(2026, 12, 10, 9, 0, 0).unwrap();
    let clock = Arc::new(crate::FixedClock::new(at));
    let Some(kit) = kit_clocked(
        vec![Arc::new(ServersModule::default()) as Arc<dyn Module>],
        clock.clone(),
    )
    .await
    else {
        return;
    };
    let services = &kit.services;
    assert!(!services.modules().is_enabled(ModuleId::Servers));
    assert!(!services.alerts().kinds().contains(&AlertKind::Servers));
    server_incidents(services, at, 2).await;
    assert!(collected(services, AlertKind::Servers).await.is_empty());
    assert_eq!(pending_servers(services).await, 2);

    let admin = owner(services).await;
    services
        .settings_ops()
        .toggle_module(ModuleId::Servers, true, admin)
        .await
        .unwrap();
    let view = services.alerts().view().await.unwrap();
    let shown = view
        .kinds
        .iter()
        .find(|k| k.kind == AlertKind::Servers)
        .unwrap();
    assert!(!shown.on);
    assert_eq!(shown.topic.as_deref(), Some("Серверы"));
    assert!(collected(services, AlertKind::Servers).await.is_empty());
    assert_eq!(
        pending_servers(services).await,
        0,
        "выключенный вид не копится"
    );

    route(services, AlertKind::Servers, true).await;
    let apart = setting(services, APART_KEY).await.unwrap();
    assert_eq!(apart["servers"]["on"], true);
    server_incidents(services, at, 5).await;
    let alerts = collected(services, AlertKind::Servers).await;
    let texts: Vec<&str> = alerts.iter().map(|a| a.html.as_str()).collect();
    let lost =
        |name: &str| format!("<b>Сервер {name} не на связи</b>\nПоследние данные пришли в 08:50");
    assert_eq!(
        texts,
        [
            lost("DE-1").as_str(),
            lost("DE-2").as_str(),
            lost("DE-3").as_str(),
            "Ещё 2 уведомления о серверах",
        ]
    );
    assert_eq!(alerts[3].path, "/admin/infra/servers");
    assert!(alerts[0].path.starts_with("/admin/infra/servers?server="));
    assert!(collected(services, AlertKind::Servers).await.is_empty());

    services
        .settings_ops()
        .toggle_module(ModuleId::Servers, false, admin)
        .await
        .unwrap();
    assert!(!services.alerts().kinds().contains(&AlertKind::Servers));
    server_incidents(services, at, 1).await;
    assert!(collected(services, AlertKind::Servers).await.is_empty());
    assert_eq!(pending_servers(services).await, 1);
    kit.db.cleanup().await;
}
