use super::reference::{Bench, bench, person, say};
use super::*;
use crate::notify::site::{cabinet_path, kind_of};
use serde_json::json;
use sn_domain::client::{IdentityKind, NewIdentity, RegistrationSource};
use sn_domain::ids::ClientId;
use sn_domain::module::ModuleId;
use sn_modules::catalog::broadcast::notices::{self, KINDS};
use sn_modules::catalog::broadcast::site;
use sn_modules::catalog::limits;

#[derive(Debug, PartialEq, Eq, sqlx::FromRow)]
struct Kept {
    kind: String,
    text: String,
    button_text: Option<String>,
    button_path: Option<String>,
    card: bool,
}

fn handler(bench: &Bench) -> NotifyHandler {
    NotifyHandler::new(&BotConfig {
        api_base: bench.server.uri(),
        ..BotConfig::default()
    })
}

async fn arrive(bench: &Bench, chat: i64, nick: &str) -> ClientId {
    handle_update(
        &bench.ctx,
        say(chat, &person(chat, "ru", Some(nick)), "/start"),
    )
    .await;
    client_of(&bench.services, chat).await.unwrap().id
}

async fn by_email(bench: &Bench, address: &str) -> ClientId {
    let mut tx = bench.services.store().begin().await.unwrap();
    let client = tx
        .clients()
        .create(&sn_store::NewClient {
            locale: sn_domain::client::Locale::Ru,
            registration_source: RegistrationSource::Web,
            note: None,
        })
        .await
        .unwrap()
        .id;
    tx.clients()
        .add_identity(
            client,
            &NewIdentity::new(IdentityKind::Email, address, true).unwrap(),
        )
        .await
        .unwrap();
    tx.commit().await.unwrap();
    client
}

async fn site_on(bench: &Bench, on: bool) {
    bench
        .services
        .modules()
        .set_enabled(bench.services.store(), ModuleId::Broadcast, true, None)
        .await
        .unwrap();
    let mut conn = bench.services.store().conn().await.unwrap();
    conn.settings()
        .set(
            site::SETTING,
            &json!({ "enabled": on, "since": "2026-01-01T00:00:00Z" }),
            None,
        )
        .await
        .unwrap();
}

async fn choose(bench: &Bench, on: &[&str], pop: &[&str]) {
    let mut conn = bench.services.store().conn().await.unwrap();
    conn.settings()
        .set(notices::SETTING, &json!({ "on": on, "pop": pop }), None)
        .await
        .unwrap();
}

async fn kept(bench: &Bench, client: ClientId) -> Vec<Kept> {
    sqlx::query_as(
        "SELECT kind, text, button_text, button_path, card FROM client_site_notices \
         WHERE client_id = $1 ORDER BY id",
    )
    .bind(client.0)
    .fetch_all(bench.db.store.pool())
    .await
    .unwrap()
}

async fn send(bench: &Bench, to: ClientId, template: &str, params: serde_json::Value) {
    let done = notify(&bench.services, &handler(bench), to, template, params).await;
    assert_eq!(done, JobResult::Done);
}

fn joined(friend: ClientId) -> serde_json::Value {
    json!({ "referral_id": friend.0 })
}

fn paid(friend: ClientId, level: i64) -> serde_json::Value {
    json!({
        "amount": "$1.50", "level": level, "referral_id": friend.0,
        "payment": "$5.00", "percent": 30
    })
}

fn restricted() -> serde_json::Value {
    json!({
        "when": "Сегодня", "per": "в день", "period": "day",
        "used_bytes": 56_263_380_992_u64, "limit_bytes": 53_687_091_200_u64,
        "until": "19 декабря, 00:00"
    })
}

#[tokio::test]
async fn по_умолчанию_на_сайт_ничего_не_пишется_и_бот_работает_как_раньше() {
    let Some(bench) = bench().await else { return };
    site_on(&bench, true).await;
    let host = arrive(&bench, 7101, "host").await;
    let friend = arrive(&bench, 7102, "lena_k").await;
    send(&bench, host, referral::TEMPLATE_JOINED, joined(friend)).await;
    assert_eq!(
        last_text(&bench.server).await,
        "Новый друг по вашей ссылке: @lena_k."
    );
    assert!(kept(&bench, host).await.is_empty());
    bench.db.cleanup().await;
}

#[tokio::test]
async fn включённое_уведомление_ложится_на_сайт_тем_же_текстом_и_один_раз() {
    let Some(bench) = bench().await else { return };
    site_on(&bench, true).await;
    choose(
        &bench,
        &[notices::REFERRAL_JOINED, notices::TRAFFIC_RESTRICTED],
        &[notices::TRAFFIC_RESTRICTED],
    )
    .await;
    let host = arrive(&bench, 7201, "host").await;
    let friend = arrive(&bench, 7202, "lena_k").await;
    send(&bench, host, referral::TEMPLATE_JOINED, joined(friend)).await;
    let bot = last_text(&bench.server).await;
    send(&bench, host, referral::TEMPLATE_JOINED, joined(friend)).await;
    send(&bench, host, limits::TEMPLATE_RESTRICTED, restricted()).await;
    let shown = kept(&bench, host).await;
    assert_eq!(
        shown,
        [
            Kept {
                kind: notices::REFERRAL_JOINED.into(),
                text: bot,
                button_text: Some("Пригласить друга".into()),
                button_path: Some("/cabinet/friends".into()),
                card: false,
            },
            Kept {
                kind: notices::TRAFFIC_RESTRICTED.into(),
                text: last_text(&bench.server).await,
                button_text: Some("Подписка".into()),
                button_path: Some("/cabinet".into()),
                card: true,
            },
        ]
    );
    assert!(shown[1].text.contains("до 19 декабря, 00:00"));
    bench.db.cleanup().await;
}

#[tokio::test]
async fn бонусы_первого_и_второго_уровня_включаются_раздельно() {
    let Some(bench) = bench().await else { return };
    site_on(&bench, true).await;
    choose(&bench, &[notices::REFERRAL_LEVEL2], &[]).await;
    let host = arrive(&bench, 7301, "host").await;
    let friend = arrive(&bench, 7302, "lena_k").await;
    send(&bench, host, referral::TEMPLATE_CREDIT, paid(friend, 1)).await;
    send(&bench, host, referral::TEMPLATE_CREDIT, paid(friend, 2)).await;
    let kinds: Vec<String> = kept(&bench, host)
        .await
        .into_iter()
        .map(|k| k.kind)
        .collect();
    assert_eq!(kinds, [notices::REFERRAL_LEVEL2]);
    choose(&bench, &[notices::REFERRAL_LEVEL1], &[]).await;
    send(&bench, host, referral::TEMPLATE_CREDIT, paid(friend, 1)).await;
    let kinds: Vec<String> = kept(&bench, host)
        .await
        .into_iter()
        .map(|k| k.kind)
        .collect();
    assert_eq!(kinds, [notices::REFERRAL_LEVEL2, notices::REFERRAL_LEVEL1]);
    bench.db.cleanup().await;
}

#[tokio::test]
async fn клиент_без_telegram_и_с_закрытым_ботом_тоже_видит_копию() {
    let Some(bench) = bench().await else { return };
    site_on(&bench, true).await;
    choose(&bench, &[notices::TRAFFIC_RESTRICTED], &[]).await;
    let web = by_email(&bench, "web-only@example.com").await;
    send(&bench, web, limits::TEMPLATE_RESTRICTED, restricted()).await;
    assert_eq!(kept(&bench, web).await.len(), 1);
    let closed = arrive(&bench, 7401, "closed").await;
    let blocked = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path_regex(r"/sendMessage$"))
        .respond_with(ResponseTemplate::new(403).set_body_json(json!({
            "ok": false, "error_code": 403, "description": "Forbidden: bot was blocked by the user"
        })))
        .mount(&blocked)
        .await;
    let to_blocked = NotifyHandler::new(&BotConfig {
        api_base: blocked.uri(),
        ..BotConfig::default()
    });
    let done = notify(
        &bench.services,
        &to_blocked,
        closed,
        limits::TEMPLATE_RESTRICTED,
        restricted(),
    )
    .await;
    assert_eq!(done, JobResult::Done);
    assert_eq!(kept(&bench, closed).await.len(), 1);
    bench.db.cleanup().await;
}

#[tokio::test]
async fn повтор_после_ошибки_телеграма_не_дублирует_копию() {
    let Some(bench) = bench().await else { return };
    site_on(&bench, true).await;
    choose(&bench, &[notices::TRAFFIC_RESTRICTED], &[]).await;
    let host = arrive(&bench, 7501, "host").await;
    let broken = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path_regex(r"/sendMessage$"))
        .respond_with(ResponseTemplate::new(500).set_body_json(json!({
            "ok": false, "error_code": 500, "description": "Internal Server Error"
        })))
        .mount(&broken)
        .await;
    let failing = NotifyHandler::new(&BotConfig {
        api_base: broken.uri(),
        ..BotConfig::default()
    });
    let first = notify(
        &bench.services,
        &failing,
        host,
        limits::TEMPLATE_RESTRICTED,
        restricted(),
    )
    .await;
    assert!(matches!(first, JobResult::Retry { .. }));
    send(&bench, host, limits::TEMPLATE_RESTRICTED, restricted()).await;
    assert_eq!(kept(&bench, host).await.len(), 1);
    bench.db.cleanup().await;
}

#[tokio::test]
async fn без_показа_на_сайте_или_без_модуля_рассылок_копий_нет() {
    let Some(bench) = bench().await else { return };
    site_on(&bench, false).await;
    choose(&bench, &[notices::TRAFFIC_RESTRICTED], &[]).await;
    let host = arrive(&bench, 7601, "host").await;
    send(&bench, host, limits::TEMPLATE_RESTRICTED, restricted()).await;
    assert!(kept(&bench, host).await.is_empty());
    site_on(&bench, true).await;
    bench
        .services
        .modules()
        .set_enabled(bench.services.store(), ModuleId::Broadcast, false, None)
        .await
        .unwrap();
    let mut later = restricted();
    later["until"] = json!("20 декабря, 00:00");
    send(&bench, host, limits::TEMPLATE_RESTRICTED, later).await;
    assert!(kept(&bench, host).await.is_empty());
    bench.db.cleanup().await;
}

#[test]
fn каждое_уведомление_каталога_находится_по_шаблону_и_наоборот() {
    let templates = [
        ("payment_paid", json!({})),
        ("topup_done", json!({})),
        ("order.fulfilled", json!({ "order_kind": "renewal" })),
        ("order.fulfilled", json!({})),
        ("subscription_expiring", json!({})),
        ("subscription.grace", json!({})),
        ("subscription.grace_limited", json!({})),
        ("subscription.grace_ending", json!({})),
        ("subscription.grace_exhausted", json!({})),
        ("autorenew_upcoming", json!({})),
        ("autorenew.failed", json!({})),
        ("autorenew.disabled", json!({})),
        ("renewal.cancelled", json!({})),
        ("renewal.upcoming", json!({})),
        ("renewal.past_due", json!({})),
        ("autorenew.charged_after_off", json!({})),
        ("payment.refunded_blocked", json!({})),
        ("payment.stars_refunded", json!({})),
        ("subscription_link", json!({})),
        ("support_reply", json!({})),
        ("payment.credited", json!({})),
        ("payment.review", json!({})),
        ("balance_admin_credit", json!({})),
        ("balance_admin_debit", json!({})),
        (sn_modules::client_discount::TEMPLATE, json!({})),
        ("email_set", json!({})),
        ("email_removed", json!({})),
        ("email_bonus", json!({})),
        ("channel_bonus", json!({})),
        ("telegram_set", json!({})),
        ("gift.ready", json!({})),
        ("gift.redeemed", json!({})),
        ("referral_joined", json!({})),
        ("referral_credit", json!({ "level": 1 })),
        ("referral_credit", json!({ "level": 2 })),
        ("referral_credit", json!({ "level": 3 })),
        ("referral_admin_credit", json!({})),
        ("referral_reward", json!({})),
        ("referral_reward_waiting", json!({})),
        ("referral_welcome", json!({})),
        ("referral_welcome_days", json!({})),
        ("referral_withdrawal_paid", json!({})),
        ("referral_withdrawal_rejected", json!({})),
        ("traffic_warning", json!({})),
        ("traffic_restricted", json!({})),
        ("traffic_lifted", json!({})),
        ("node_quota_warning", json!({})),
        ("node_quota_cut", json!({})),
        ("node_quota_early", json!({})),
        ("node_quota_back", json!({})),
        ("torrent_warning", json!({})),
        ("torrent_restricted", json!({})),
        ("torrent_lifted", json!({})),
        ("sharing_warning", json!({})),
        ("sharing_suspended", json!({})),
        ("sharing_resumed", json!({})),
        ("oauth_linked", json!({})),
        ("oauth_unlinked", json!({})),
        ("password_issued", json!({})),
        ("contest_won", json!({})),
        ("contest_waiting", json!({})),
        ("carryover.approved", json!({})),
        ("carryover.rejected", json!({})),
    ];
    let found: std::collections::BTreeSet<&str> = templates
        .iter()
        .map(|(template, params)| kind_of(template, params).unwrap_or_else(|| panic!("{template}")))
        .collect();
    let catalog: std::collections::BTreeSet<&str> = KINDS.iter().map(|kind| kind.id).collect();
    assert_eq!(found, catalog);
    assert_eq!(
        kind_of("referral_credit", &json!({})),
        Some(notices::REFERRAL_LEVEL1)
    );
    assert_eq!(kind_of("text", &json!({ "text": "Привет" })), None);
    assert_eq!(kind_of(crate::gram_wallet::TEMPLATE, &json!({})), None);
}

#[test]
fn кнопки_бота_ведут_в_разделы_кабинета() {
    assert_eq!(
        cabinet_path("x:referral").as_deref(),
        Some("/cabinet/friends")
    );
    assert_eq!(cabinet_path("subs").as_deref(), Some("/cabinet"));
    assert_eq!(cabinet_path("bal").as_deref(), Some("/cabinet/topup"));
    assert_eq!(
        cabinet_path(crate::buy::RENEW).as_deref(),
        Some("/cabinet/pay")
    );
    assert_eq!(cabinet_path("sup:42").as_deref(), Some("/cabinet/help/42"));
    assert_eq!(cabinet_path("opt:7:t").as_deref(), Some("/cabinet/addons"));
    assert_eq!(cabinet_path("x:contests"), None);
    assert_eq!(cabinet_path("sup:-1"), None);
}
