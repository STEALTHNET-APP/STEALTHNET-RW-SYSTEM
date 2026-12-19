use super::renewal_devices::{options_on, subscribed, with_extra};
use super::*;
use crate::session::Session;
use chrono::{Duration, Utc};
use sn_domain::ids::RemnaUserId;
use sn_domain::subscription::{
    AutoRenewState, RemnaLink, RemnaMirror, SubscriptionKind, SubscriptionStatus,
};
use sn_domain::tariff::Tariff;
use sn_store::NewSubscription;

async fn not_offered(db: &TestDb, category: &str, name: &str, max: u32) -> Tariff {
    let tariff = with_extra(db, category, name, max).await;
    sqlx::query("UPDATE tariffs SET extra_devices_offer_new = false WHERE id = $1")
        .bind(tariff.id.0)
        .execute(db.store.pool())
        .await
        .unwrap();
    let mut conn = db.store.conn().await.unwrap();
    let tariff = conn.tariffs().get(tariff.id).await.unwrap();
    assert_eq!(
        tariff.devices.extra.as_ref().map(|e| e.offer_new),
        Some(false)
    );
    tariff
}

async fn on_trial(db: &TestDb, client_id: ClientId, tariff: &Tariff, user: i64) {
    let mut conn = db.store.conn().await.unwrap();
    let trial = conn
        .subscriptions()
        .create(&NewSubscription {
            client_id,
            tariff_id: Some(tariff.id),
            kind: SubscriptionKind::Trial,
            extra_devices: 0,
            autorenew: AutoRenewState::default(),
        })
        .await
        .unwrap();
    conn.subscriptions()
        .link_remna(
            trial.id,
            &RemnaLink {
                user_id: RemnaUserId(user),
                username: format!("trial_{user}"),
                short_uuid: None,
            },
        )
        .await
        .unwrap();
    conn.subscriptions()
        .apply_mirror(
            trial.id,
            &RemnaMirror {
                status: Some(SubscriptionStatus::Active),
                expire_at: Some(Utc::now() + Duration::days(2)),
                ..RemnaMirror::default()
            },
        )
        .await
        .unwrap();
}

async fn cart_devices(services: &Services, chat: i64) -> u32 {
    Session::load(services, chat)
        .await
        .unwrap()
        .cart
        .unwrap()
        .extra_devices
}

async fn pick(ctx: &BotCtx, chat: i64, first: i64, tariff: &Tariff) {
    handle_update(
        ctx,
        callback_update(first, chat, &format!("t:{}", tariff.id)),
    )
    .await;
    handle_update(
        ctx,
        callback_update(first + 1, chat, &format!("p:{}", tariff.periods[0].id)),
    )
    .await;
}

#[tokio::test]
async fn новая_подписка_без_предложения_доп_устройств_сразу_переходит_к_оплате() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    options_on(&services).await;
    let standard = not_offered(&db, "Обычный", "Стандарт", 2).await;
    handle_update(&ctx, text_update(1, 791, "/start")).await;
    handle_update(&ctx, callback_update(2, 791, "buy")).await;
    pick(&ctx, 791, 3, &standard).await;
    let summary = last_text(&server).await;
    assert!(summary.contains("<b>Оплата</b>"), "{summary}");
    assert!(!summary.contains("Добавить ещё?"), "{summary}");
    assert!(summary.contains("Устройств: 3"), "{summary}");
    assert!(!summary.contains("Доп. устройства"), "{summary}");
    assert!(summary.contains("К оплате: <b>$2.99</b>"), "{summary}");
    assert_eq!(cart_devices(&services, 791).await, 0);
    assert!(!last_buttons(&server).await.contains(&"dv".to_string()));
    assert!(
        !last_labels(&server)
            .await
            .contains(&"Изменить доп. устройства".to_string())
    );
    handle_update(&ctx, callback_update(5, 791, "dv")).await;
    let again = last_text(&server).await;
    assert!(!again.contains("Добавить ещё?"), "{again}");
    assert!(again.contains("К оплате: <b>$2.99</b>"), "{again}");
    handle_update(&ctx, callback_update(6, 791, "d:2")).await;
    let summary = last_text(&server).await;
    assert!(
        summary.contains("Доп. устройства: 2 × 1\u{a0}месяц — $2.00"),
        "сервер не запрещает доп. устройства: {summary}"
    );
    db.cleanup().await;
}

#[tokio::test]
async fn после_пробной_подписки_шаг_устройств_пропускается_только_у_выключенного_тарифа() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    options_on(&services).await;
    let offered = with_extra(&db, "Обычный", "Стандарт", 2).await;
    let quiet = not_offered(&db, "Быстрый", "Премиум", 2).await;
    handle_update(&ctx, text_update(1, 792, "/start")).await;
    let client = client_of(&services, 792).await.unwrap();
    on_trial(&db, client.id, &offered, 95).await;
    handle_update(&ctx, callback_update(2, 792, "buy")).await;
    pick(&ctx, 792, 3, &offered).await;
    let screen = last_text(&server).await;
    assert!(screen.contains("Добавить ещё?"), "{screen}");
    handle_update(&ctx, callback_update(5, 792, "buy")).await;
    pick(&ctx, 792, 6, &quiet).await;
    let summary = last_text(&server).await;
    assert!(!summary.contains("Добавить ещё?"), "{summary}");
    assert!(summary.contains("К оплате: <b>$2.99</b>"), "{summary}");
    assert!(!last_buttons(&server).await.contains(&"dv".to_string()));
    assert_eq!(cart_devices(&services, 792).await, 0);
    db.cleanup().await;
}

#[tokio::test]
async fn продление_без_предложения_новым_подпискам_как_раньше() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    options_on(&services).await;
    let standard = not_offered(&db, "Обычный", "Стандарт", 3).await;
    with_extra(&db, "Быстрый", "Премиум", 3).await;
    handle_update(&ctx, text_update(1, 793, "/start")).await;
    let client = client_of(&services, 793).await.unwrap();
    subscribed(&db, client.id, &standard, 2, 96).await;
    handle_update(&ctx, callback_update(2, 793, "buy")).await;
    pick(&ctx, 793, 3, &standard).await;
    let summary = last_text(&server).await;
    assert!(summary.contains("Продление"), "{summary}");
    assert!(
        summary.contains("Доп. устройства: 2 × 1\u{a0}месяц — $2.00"),
        "{summary}"
    );
    assert_eq!(cart_devices(&services, 793).await, 2);
    assert!(last_buttons(&server).await.contains(&"dv".to_string()));
    handle_update(&ctx, callback_update(5, 793, "dv")).await;
    let choice = last_text(&server).await;
    assert!(choice.contains("Добавить ещё?"), "{choice}");
    db.cleanup().await;
}

#[tokio::test]
async fn смена_тарифа_без_предложения_новым_подпискам_спрашивает_устройства_как_раньше() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    options_on(&services).await;
    let standard = not_offered(&db, "Обычный", "Стандарт", 3).await;
    let premium = not_offered(&db, "Быстрый", "Премиум", 3).await;
    handle_update(&ctx, text_update(1, 794, "/start")).await;
    let client = client_of(&services, 794).await.unwrap();
    subscribed(&db, client.id, &standard, 0, 97).await;
    handle_update(&ctx, callback_update(2, 794, "buy")).await;
    pick(&ctx, 794, 3, &premium).await;
    let screen = last_text(&server).await;
    assert!(screen.contains("Добавить ещё?"), "{screen}");
    handle_update(&ctx, callback_update(5, 794, "d:1")).await;
    let summary = last_text(&server).await;
    assert!(summary.contains("Будет переход на тариф"), "{summary}");
    assert!(
        summary.contains("Доп. устройства: 1 × 1\u{a0}месяц"),
        "{summary}"
    );
    db.cleanup().await;
}

#[tokio::test]
async fn докупка_устройств_к_подписке_остаётся_при_выключенном_предложении() {
    let Some((db, services, server, ctx)) = setup().await else {
        return;
    };
    options_on(&services).await;
    let standard = not_offered(&db, "Обычный", "Стандарт", 3).await;
    handle_update(&ctx, text_update(1, 795, "/start")).await;
    let client = client_of(&services, 795).await.unwrap();
    let sub = subscribed(&db, client.id, &standard, 0, 98).await;
    handle_update(&ctx, callback_update(2, 795, "x:options")).await;
    let counts = last_buttons(&server).await;
    assert!(counts.contains(&format!("opt:{sub}:d:2")), "{counts:?}");
    handle_update(&ctx, callback_update(3, 795, &format!("opt:{sub}:d:2"))).await;
    let summary = last_text(&server).await;
    assert!(summary.contains("Доп. устройства: +2"), "{summary}");
    db.cleanup().await;
}
