use super::testkit::*;
use crate::fulfillment::FulfillmentOutcome;
use crate::fulfillment::naming_tests::set_multi;
use chrono::{Duration, Utc};
use sn_domain::client::{IdentityKind, NewIdentity};
use sn_domain::ids::{AdminId, ClientId, OrderId};
use sn_domain::plan::whole_seconds;
use sn_domain::settings::{RetiredVariant, TrialSettings, TrialVariant, keys};
use sn_domain::subscription::{AutoRenewState, Subscription, SubscriptionKind, SubscriptionStatus};
use sn_store::Db;

fn pair() -> Vec<TrialVariant> {
    vec![
        trial_variant(1, "Обычный", true, 3, 1, &[1]),
        trial_variant(2, "Мобильный", true, 2, 1, &[2]),
    ]
}

async fn save(kit: &Kit, change: impl FnOnce(&mut TrialSettings)) {
    let mut trial = TrialSettings {
        enabled: true,
        each_variant: true,
        variants: pair(),
        ..TrialSettings::default()
    };
    change(&mut trial);
    {
        let mut conn = kit.services.store().conn().await.unwrap();
        conn.settings()
            .set_as(keys::TRIAL, &trial, None)
            .await
            .unwrap();
    }
    kit.services.reload().await.unwrap();
    kit.services.set_remna(Some(kit.remna.clone()));
}

async fn left(kit: &Kit, client_id: ClientId) -> Vec<u32> {
    let checkout = kit.services.checkout();
    let offer = checkout.trial_offer(client_id).await.unwrap();
    let ids: Vec<u32> = offer.variants.iter().map(|v| v.id).collect();
    assert_eq!(offer.available, !ids.is_empty());
    assert_eq!(
        checkout.trial_open(client_id).await.unwrap(),
        !ids.is_empty()
    );
    ids
}

async fn refusal(kit: &Kit, client_id: ClientId, variant: Option<u32>) -> String {
    kit.services
        .checkout()
        .start_trial(client_id, variant)
        .await
        .unwrap_err()
        .code()
        .to_string()
}

async fn deliver(kit: &Kit, order_id: OrderId) -> Subscription {
    let outcome = kit.services.fulfillment().run(order_id).await.unwrap();
    assert!(
        matches!(outcome, FulfillmentOutcome::Done { .. }),
        "{outcome:?}"
    );
    let order = order(&kit.services, order_id).await;
    subscription(&kit.services, &order).await
}

async fn take(kit: &Kit, client_id: ClientId, variant: u32) -> Subscription {
    let order_id = kit
        .services
        .checkout()
        .start_trial(client_id, Some(variant))
        .await
        .unwrap();
    deliver(kit, order_id).await
}

async fn finish(kit: &Kit, subscription: &Subscription) -> Subscription {
    expire_in(
        kit,
        subscription,
        Utc::now() - Duration::hours(1),
        SubscriptionStatus::Expired,
    )
    .await
}

async fn add_email(kit: &Kit, client_id: ClientId, email: &str) {
    let mut conn = kit.services.store().conn().await.unwrap();
    conn.clients()
        .add_identity(
            client_id,
            &NewIdentity::new(IdentityKind::Email, email, true).unwrap(),
        )
        .await
        .unwrap();
}

async fn add_telegram(kit: &Kit, client_id: ClientId, telegram_id: i64) {
    let mut conn = kit.services.store().conn().await.unwrap();
    conn.clients()
        .add_identity(
            client_id,
            &NewIdentity::new(IdentityKind::Telegram, &telegram_id.to_string(), true).unwrap(),
        )
        .await
        .unwrap();
}

async fn release(kit: &Kit, client_id: ClientId, kind: IdentityKind) {
    sqlx::query("DELETE FROM client_identities WHERE client_id = $1 AND kind = $2")
        .bind(client_id.0)
        .bind(kind.as_str())
        .execute(kit.services.store().pool())
        .await
        .unwrap();
}

async fn rows(kit: &Kit, table: &str) -> i64 {
    sqlx::query_scalar(&format!("SELECT count(*) FROM {table}"))
        .fetch_one(kit.services.store().pool())
        .await
        .unwrap()
}

#[tokio::test]
async fn два_варианта_по_очереди_на_той_же_ссылке() {
    let Some(kit) = kit().await else { return };
    save(&kit, |_| {}).await;
    let id = client(&kit.services, 901).await;
    assert_eq!(left(&kit, id).await, [1, 2]);
    assert_eq!(refusal(&kit, id, None).await, "trial.variant_required");
    let order_id = kit
        .services
        .checkout()
        .start_trial(id, Some(2))
        .await
        .unwrap();
    assert!(left(&kit, id).await.is_empty());
    assert!(kit.services.checkout().trial_preparing(id).await.unwrap());
    assert_eq!(refusal(&kit, id, Some(1)).await, "trial.preparing");
    let first = deliver(&kit, order_id).await;
    assert!(!kit.services.checkout().trial_preparing(id).await.unwrap());
    assert!(left(&kit, id).await.is_empty());
    assert_eq!(refusal(&kit, id, Some(1)).await, "trial.running");
    let before = remna_user(&kit, &first).await;
    assert_eq!(before.squad_ids(), vec![squad(2)]);

    finish(&kit, &first).await;
    assert_eq!(left(&kit, id).await, [1]);
    assert_eq!(refusal(&kit, id, Some(2)).await, "trial.variant_used");
    let order_id = kit.services.checkout().start_trial(id, None).await.unwrap();
    let second = deliver(&kit, order_id).await;
    assert_eq!(second.id, first.id);
    assert_eq!(second.remna, first.remna);
    assert_eq!(second.kind, SubscriptionKind::Trial);
    let after = remna_user(&kit, &second).await;
    assert_eq!(after.short_uuid, before.short_uuid);
    assert_eq!(after.subscription_url, before.subscription_url);
    assert_eq!(after.username, before.username);
    assert_eq!(after.squad_ids(), vec![squad(1)]);
    assert_eq!(kit.remna.users().len(), 1);
    let order = order(&kit.services, order_id).await;
    assert_eq!((after.expire_at - order.paid_at.unwrap()).num_hours(), 72);

    finish(&kit, &second).await;
    assert!(left(&kit, id).await.is_empty());
    for variant in [None, Some(1), Some(2)] {
        assert_eq!(refusal(&kit, id, variant).await, "trial.used");
    }
    assert_eq!(rows(&kit, "trial_claims").await, 0);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn два_одновременных_запроса_дают_один_пробный() {
    let Some(kit) = kit().await else { return };
    save(&kit, |_| {}).await;
    let id = client(&kit.services, 902).await;
    let checkout = kit.services.checkout();
    let (a, b) = tokio::join!(
        checkout.start_trial(id, Some(1)),
        checkout.start_trial(id, Some(2))
    );
    assert_eq!(usize::from(a.is_ok()) + usize::from(b.is_ok()), 1);
    let refused = a.as_ref().err().or(b.as_ref().err()).unwrap();
    assert_eq!(refused.code(), "trial.preparing");
    let order_id = a.or(b).unwrap();
    let first = deliver(&kit, order_id).await;
    finish(&kit, &first).await;
    let last = left(&kit, id).await;
    assert_eq!(last.len(), 1);
    let (a, b) = tokio::join!(
        checkout.start_trial(id, Some(last[0])),
        checkout.start_trial(id, Some(last[0]))
    );
    assert_eq!(usize::from(a.is_ok()) + usize::from(b.is_ok()), 1);
    assert_eq!(rows(&kit, "orders").await, 2);
    kit.db.cleanup().await;
}

async fn delete_own(kit: &Kit, client_id: ClientId) {
    kit.services.clients().delete_own(client_id).await.unwrap();
}

#[tokio::test]
async fn после_удаления_аккаунта_пробный_период_второй_раз_не_дают() {
    let Some(kit) = kit().await else { return };
    save(&kit, |trial| trial.each_variant = false).await;
    let id = client(&kit.services, 951).await;
    add_email(&kit, id, "gone@example.com").await;
    let trial = take(&kit, id, 1).await;
    finish(&kit, &trial).await;
    delete_own(&kit, id).await;
    assert_eq!(rows(&kit, "trial_claims").await, 0);
    let by_telegram = client(&kit.services, 951).await;
    assert_ne!(by_telegram, id);
    assert!(left(&kit, by_telegram).await.is_empty());
    assert_eq!(refusal(&kit, by_telegram, Some(1)).await, "trial.used");
    let by_email = client(&kit.services, 952).await;
    assert_eq!(left(&kit, by_email).await, [1, 2]);
    add_email(&kit, by_email, "gone@example.com").await;
    assert!(left(&kit, by_email).await.is_empty());
    assert_eq!(refusal(&kit, by_email, Some(2)).await, "trial.used");

    delete_own(&kit, by_telegram).await;
    let third = client(&kit.services, 951).await;
    assert!(left(&kit, third).await.is_empty(), "отметка остаётся");
    kit.services
        .clients()
        .delete(third, crate::Actor::Admin(AdminId(1)))
        .await
        .unwrap();
    let fourth = client(&kit.services, 951).await;
    assert_eq!(
        left(&kit, fourth).await,
        [1, 2],
        "администратор снял отметку"
    );
    kit.db.cleanup().await;
}

#[tokio::test]
async fn после_удаления_аккаунта_помнится_каждый_взятый_вариант() {
    let Some(kit) = kit().await else { return };
    save(&kit, |_| {}).await;
    let id = client(&kit.services, 961).await;
    let trial = take(&kit, id, 1).await;
    finish(&kit, &trial).await;
    delete_own(&kit, id).await;
    assert_eq!(rows(&kit, "trial_variant_claims").await, 0);
    let back = client(&kit.services, 961).await;
    assert_eq!(left(&kit, back).await, [2]);
    assert_eq!(refusal(&kit, back, Some(1)).await, "trial.variant_used");
    let second = take(&kit, back, 2).await;
    finish(&kit, &second).await;
    delete_own(&kit, back).await;
    let third = client(&kit.services, 961).await;
    assert!(left(&kit, third).await.is_empty());
    save(&kit, |trial| trial.each_variant = false).await;
    assert_eq!(refusal(&kit, third, Some(2)).await, "trial.used");
    kit.db.cleanup().await;
}

#[tokio::test]
async fn удаление_без_пробного_периода_его_не_отнимает() {
    let Some(kit) = kit().await else { return };
    save(&kit, |trial| trial.each_variant = false).await;
    let empty = client(&kit.services, 971).await;
    delete_own(&kit, empty).await;
    let back = client(&kit.services, 971).await;
    assert_eq!(left(&kit, back).await, [1, 2]);

    let tariff = standard(&kit.services).await;
    let buyer = client(&kit.services, 972).await;
    provision(&kit, buyer, &tariff, 30).await;
    assert!(left(&kit, buyer).await.is_empty());
    delete_own(&kit, buyer).await;
    let back = client(&kit.services, 972).await;
    assert!(
        left(&kit, back).await.is_empty(),
        "пробный период только до первой подписки"
    );
    kit.db.cleanup().await;
}

async fn old_trial(kit: &Kit, telegram_id: i64, variant: u32) -> ClientId {
    save(kit, |trial| trial.each_variant = false).await;
    let id = client(&kit.services, telegram_id).await;
    let trial = take(kit, id, variant).await;
    finish(kit, &trial).await;
    assert_eq!(rows(kit, "trial_variant_claims").await, 0);
    save(kit, |_| {}).await;
    id
}

#[tokio::test]
async fn прежняя_запись_с_известным_вариантом_закрывает_только_его() {
    let Some(kit) = kit().await else { return };
    let id = old_trial(&kit, 903, 1).await;
    assert_eq!(left(&kit, id).await, [2]);
    assert_eq!(refusal(&kit, id, Some(1)).await, "trial.variant_used");
    save(&kit, |trial| {
        trial
            .variants
            .push(trial_variant(3, "Новый", true, 5, 1, &[3]));
        trial.variants[1].name = " мобильный ".into();
    })
    .await;
    assert_eq!(left(&kit, id).await, [2, 3]);
    add_email(&kit, id, "old@example.com").await;
    let trial = take(&kit, id, 2).await;
    assert_eq!(rows(&kit, "trial_variant_claims").await, 4);
    finish(&kit, &trial).await;
    assert_eq!(left(&kit, id).await, [3]);
    release(&kit, id, IdentityKind::Email).await;
    let other = client(&kit.services, 931).await;
    add_email(&kit, other, "old@example.com").await;
    assert_eq!(left(&kit, other).await, [3]);
    save(&kit, |trial| trial.each_variant = false).await;
    assert!(left(&kit, other).await.is_empty());
    assert_eq!(refusal(&kit, other, Some(2)).await, "trial.used");
    kit.db.cleanup().await;
}

#[tokio::test]
async fn прежняя_запись_об_удалённом_варианте_закрывает_только_его() {
    let Some(kit) = kit().await else { return };
    let id = old_trial(&kit, 932, 2).await;
    save(&kit, |trial| {
        trial.variants.truncate(1);
        trial.retired = vec![RetiredVariant {
            id: 2,
            name: "Мобильный".into(),
        }];
        trial
            .variants
            .push(trial_variant(3, "МОБИЛЬНЫЙ", true, 2, 1, &[2]));
    })
    .await;
    assert_eq!(left(&kit, id).await, [1]);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn прежняя_запись_без_понятного_варианта_закрывает_все() {
    let Some(kit) = kit().await else { return };
    let id = old_trial(&kit, 933, 1).await;
    save(&kit, |trial| trial.variants[0].name = "Базовый".into()).await;
    assert!(left(&kit, id).await.is_empty());
    for variant in [Some(1), Some(2)] {
        assert_eq!(refusal(&kit, id, variant).await, "trial.used");
    }

    save(&kit, |_| {}).await;
    assert_eq!(left(&kit, id).await, [2]);
    release(&kit, id, IdentityKind::Telegram).await;
    let other = client(&kit.services, 933).await;
    assert_ne!(other, id);
    assert!(left(&kit, other).await.is_empty());
    assert_eq!(refusal(&kit, other, Some(2)).await, "trial.used");

    let moved = client(&kit.services, 934).await;
    sqlx::query("INSERT INTO trial_claims (kind, value, client_id) VALUES ('telegram', '934', $1)")
        .bind(moved.0)
        .execute(kit.services.store().pool())
        .await
        .unwrap();
    assert!(left(&kit, moved).await.is_empty());
    assert_eq!(refusal(&kit, moved, Some(2)).await, "trial.used");
    kit.db.cleanup().await;
}

#[tokio::test]
async fn безымянный_вариант_узнаётся_по_общему_названию() {
    let Some(kit) = kit().await else { return };
    let id = client(&kit.services, 935).await;
    let unnamed = |trial: &mut TrialSettings| {
        trial.variants.truncate(1);
        trial.variants[0].name = String::new();
    };
    save(&kit, |trial| {
        unnamed(trial);
        trial.each_variant = false;
    })
    .await;
    let first = take(&kit, id, 1).await;
    finish(&kit, &first).await;
    save(&kit, |trial| {
        unnamed(trial);
        trial
            .variants
            .push(trial_variant(2, "Мобильный", true, 2, 1, &[2]));
    })
    .await;
    assert_eq!(left(&kit, id).await, [2]);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn оба_варианта_сразу_отдельными_подписками() {
    let Some(kit) = kit().await else { return };
    set_multi(&kit, true).await;
    save(&kit, |trial| trial.with_subscription = true).await;
    let id = client(&kit.services, 936).await;
    let checkout = kit.services.checkout();
    let (a, b) = tokio::join!(
        checkout.start_trial(id, Some(1)),
        checkout.start_trial(id, Some(2))
    );
    assert_eq!(usize::from(a.is_ok()) + usize::from(b.is_ok()), 1);
    let refused = a.as_ref().err().or(b.as_ref().err()).unwrap();
    assert_eq!(refused.code(), "trial.preparing");
    let first = deliver(&kit, a.or(b).unwrap()).await;
    let before = remna_user(&kit, &first).await;
    let rest = left(&kit, id).await;
    assert_eq!(rest.len(), 1);
    let second = take(&kit, id, rest[0]).await;
    assert_ne!(second.id, first.id);
    assert_eq!(kit.remna.users().len(), 2);
    let after = remna_user(&kit, &first).await;
    assert_eq!(after.expire_at, before.expire_at);
    assert_eq!(after.traffic_limit_bytes, before.traffic_limit_bytes);
    assert_eq!(after.squad_ids(), before.squad_ids());
    assert_ne!(
        remna_user(&kit, &second).await.subscription_url,
        before.subscription_url
    );
    assert!(left(&kit, id).await.is_empty());
    assert_eq!(refusal(&kit, id, Some(1)).await, "trial.used");

    save(&kit, |trial| {
        trial.with_subscription = true;
        trial
            .variants
            .push(trial_variant(3, "Третий", true, 5, 1, &[3]));
    })
    .await;
    assert_eq!(left(&kit, id).await, [3]);
    finish(&kit, &first).await;
    let third = take(&kit, id, 3).await;
    assert_eq!(third.id, first.id);
    assert_eq!(third.remna, first.remna);
    assert_eq!(kit.remna.users().len(), 2);
    assert_eq!(
        remna_user(&kit, &second).await.expire_at,
        second.mirror.expire_at.unwrap()
    );
    let names: Vec<Option<String>> = kit
        .services
        .subscriptions()
        .list_for_client(id)
        .await
        .unwrap()
        .into_iter()
        .map(|view| view.trial_name)
        .collect();
    assert_eq!(names[0].as_deref(), Some("Третий"));
    assert!(names[1].is_some() && names[1] != names[0]);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn без_второй_галочки_или_при_одной_подписке_по_очереди() {
    let Some(kit) = kit().await else { return };
    for (telegram_id, multi, beside) in [(937, true, false), (938, false, true)] {
        set_multi(&kit, multi).await;
        save(&kit, |trial| trial.with_subscription = beside).await;
        let id = client(&kit.services, telegram_id).await;
        let first = take(&kit, id, 1).await;
        assert!(left(&kit, id).await.is_empty());
        assert_eq!(refusal(&kit, id, Some(2)).await, "trial.running");
        finish(&kit, &first).await;
        assert_eq!(take(&kit, id, 2).await.id, first.id);
    }
    kit.db.cleanup().await;
}

#[tokio::test]
async fn тариф_заменяет_выбранный_пробный_а_без_выбора_тот_что_раньше_закончится() {
    let Some(kit) = kit().await else { return };
    set_multi(&kit, true).await;
    save(&kit, |trial| trial.with_subscription = true).await;
    let id = client(&kit.services, 939).await;
    let long = take(&kit, id, 1).await;
    let short = take(&kit, id, 2).await;
    let tariff = standard(&kit.services).await;
    let checkout = kit.services.checkout();
    let mut cart = cart(&tariff, 30, None);
    let current = async |cart: &crate::checkout::CartRequest| {
        let view = checkout.quote(id, cart).await.unwrap();
        let current = view.current.unwrap();
        (current.subscription_id, current.trial_name)
    };
    assert_eq!(current(&cart).await, (short.id, Some("Мобильный".into())));
    cart.subscription_id = Some(long.id);
    assert_eq!(current(&cart).await, (long.id, Some("Обычный".into())));
    save(&kit, |trial| trial.each_variant = false).await;
    cart.subscription_id = None;
    assert_eq!(current(&cart).await, (long.id, None));
    kit.db.cleanup().await;
}

#[tokio::test]
async fn другая_почта_и_другой_телеграм_право_не_возвращают() {
    let Some(kit) = kit().await else { return };
    save(&kit, |_| {}).await;
    let first = client(&kit.services, 904).await;
    let trial = take(&kit, first, 1).await;
    finish(&kit, &trial).await;
    add_email(&kit, first, "one@example.com").await;
    assert_eq!(left(&kit, first).await, [2]);
    let trial = take(&kit, first, 2).await;
    finish(&kit, &trial).await;

    release(&kit, first, IdentityKind::Email).await;
    let by_email = client(&kit.services, 905).await;
    add_email(&kit, by_email, "one@example.com").await;
    assert!(left(&kit, by_email).await.is_empty());
    assert_eq!(refusal(&kit, by_email, Some(1)).await, "trial.used");

    release(&kit, first, IdentityKind::Telegram).await;
    add_telegram(&kit, first, 906).await;
    assert!(left(&kit, first).await.is_empty());
    assert_eq!(refusal(&kit, first, Some(2)).await, "trial.used");
    let by_telegram = client(&kit.services, 904).await;
    assert_ne!(by_telegram, first);
    assert!(left(&kit, by_telegram).await.is_empty());
    kit.db.cleanup().await;
}

#[tokio::test]
async fn взятый_вариант_помнится_на_каждом_входе_клиента() {
    let Some(kit) = kit().await else { return };
    save(&kit, |_| {}).await;
    let first = client(&kit.services, 907).await;
    add_email(&kit, first, "two@example.com").await;
    take(&kit, first, 2).await;
    assert_eq!(rows(&kit, "trial_variant_claims").await, 2);
    release(&kit, first, IdentityKind::Email).await;
    let second = client(&kit.services, 908).await;
    assert_eq!(left(&kit, second).await, [1, 2]);
    add_email(&kit, second, "two@example.com").await;
    assert_eq!(left(&kit, second).await, [1]);
    assert_eq!(refusal(&kit, second, Some(2)).await, "trial.variant_used");
    take(&kit, second, 1).await;
    kit.db.cleanup().await;
}

#[tokio::test]
async fn удалённый_вариант_не_возвращает_право() {
    let Some(kit) = kit().await else { return };
    let admin: AdminId = kit
        .services
        .auth()
        .upsert_owner("owner@example.com", "correct horse battery")
        .await
        .unwrap()
        .0;
    save(&kit, |_| {}).await;
    let id = client(&kit.services, 909).await;
    let trial = take(&kit, id, 2).await;
    finish(&kit, &trial).await;
    let ops = kit.services.settings_ops();
    let mut shorter = kit.services.settings().trial.clone();
    shorter.variants.retain(|v| v.id != 2);
    let saved = ops.update_trial(&shorter, admin).await.unwrap();
    assert_eq!(saved.retired.len(), 1);
    kit.services.reload().await.unwrap();
    kit.services.set_remna(Some(kit.remna.clone()));
    assert_eq!(left(&kit, id).await, [1]);
    assert_eq!(
        refusal(&kit, id, Some(2)).await,
        "trial.variant_unavailable"
    );
    let mut grown = kit.services.settings().trial.clone();
    grown
        .variants
        .push(trial_variant(0, "Мобильный", true, 2, 1, &[2]));
    grown.retired = Vec::new();
    let saved = kit
        .services
        .settings_ops()
        .update_trial(&grown, admin)
        .await
        .unwrap();
    let ids: Vec<u32> = saved.variants.iter().map(|v| v.id).collect();
    assert_eq!(ids, [1, 3]);
    kit.services.reload().await.unwrap();
    kit.services.set_remna(Some(kit.remna.clone()));
    assert_eq!(left(&kit, id).await, [1]);
    assert_eq!(refusal(&kit, id, Some(3)).await, "trial.variant_used");
    let newcomer = client(&kit.services, 920).await;
    assert_eq!(left(&kit, newcomer).await, [1, 3]);
    let mut other = kit.services.settings().trial.clone();
    other
        .variants
        .push(trial_variant(0, "Домашний", true, 2, 1, &[3]));
    let saved = kit
        .services
        .settings_ops()
        .update_trial(&other, admin)
        .await
        .unwrap();
    kit.services.reload().await.unwrap();
    kit.services.set_remna(Some(kit.remna.clone()));
    assert_eq!(left(&kit, id).await, [1, 4]);
    let mut revived = saved.clone();
    revived.variants[1].id = 2;
    kit.services
        .settings_ops()
        .update_trial(&revived, admin)
        .await
        .unwrap();
    kit.services.reload().await.unwrap();
    kit.services.set_remna(Some(kit.remna.clone()));
    assert_eq!(left(&kit, id).await, [1, 4]);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn выключенная_настройка_оставляет_всё_прежним() {
    let Some(kit) = kit().await else { return };
    save(&kit, |trial| {
        trial.each_variant = false;
        trial.with_subscription = true;
    })
    .await;
    let id = client(&kit.services, 910).await;
    assert_eq!(left(&kit, id).await, [1, 2]);
    let order_id = kit
        .services
        .checkout()
        .start_trial(id, Some(1))
        .await
        .unwrap();
    assert_eq!(order(&kit.services, order_id).await.subscription_id, None);
    let trial = deliver(&kit, order_id).await;
    assert_eq!(rows(&kit, "trial_claims").await, 1);
    assert_eq!(rows(&kit, "trial_variant_claims").await, 0);
    assert_eq!(refusal(&kit, id, Some(2)).await, "trial.has_subscription");
    finish(&kit, &trial).await;
    assert!(left(&kit, id).await.is_empty());
    assert_eq!(refusal(&kit, id, Some(2)).await, "trial.has_subscription");
    let stored: serde_json::Value = serde_json::to_value(TrialSettings {
        enabled: true,
        variants: pair(),
        ..TrialSettings::default()
    })
    .unwrap();
    for key in ["each_variant", "with_subscription", "retired"] {
        assert!(stored.get(key).is_none(), "{key}");
    }
    kit.db.cleanup().await;
}

#[tokio::test]
async fn после_выключения_настройки_взятое_помнится() {
    let Some(kit) = kit().await else { return };
    save(&kit, |_| {}).await;
    let first = client(&kit.services, 911).await;
    add_email(&kit, first, "three@example.com").await;
    take(&kit, first, 1).await;
    release(&kit, first, IdentityKind::Email).await;
    save(&kit, |trial| trial.each_variant = false).await;
    let second = client(&kit.services, 912).await;
    add_email(&kit, second, "three@example.com").await;
    assert!(left(&kit, second).await.is_empty());
    assert_eq!(refusal(&kit, second, Some(2)).await, "trial.used");
    kit.db.cleanup().await;
}

#[tokio::test]
async fn платная_подписка_закрывает_пробный_пока_нет_галочки() {
    let Some(kit) = kit().await else { return };
    set_multi(&kit, true).await;
    save(&kit, |_| {}).await;
    let id = client(&kit.services, 913).await;
    let tariff = standard(&kit.services).await;
    let paid = provision(&kit, id, &tariff, 30).await;
    assert!(left(&kit, id).await.is_empty());
    assert_eq!(refusal(&kit, id, Some(1)).await, "trial.subscribed");

    save(&kit, |trial| trial.with_subscription = true).await;
    assert_eq!(left(&kit, id).await, [1, 2]);
    let trial = take(&kit, id, 1).await;
    assert_ne!(trial.id, paid.id);
    assert_eq!(kit.remna.users().len(), 2);
    assert_eq!(left(&kit, id).await, [2]);
    finish(&kit, &trial).await;
    let second = take(&kit, id, 2).await;
    assert_eq!(second.id, trial.id);
    assert_eq!(second.remna, trial.remna);
    let mut conn = kit.services.store().conn().await.unwrap();
    let same = conn.subscriptions().get(paid.id).await.unwrap();
    assert_eq!(same.mirror.expire_at, paid.mirror.expire_at);
    assert_eq!(same.kind, SubscriptionKind::Paid);
    drop(conn);

    set_multi(&kit, false).await;
    let single = client(&kit.services, 914).await;
    provision(&kit, single, &tariff, 30).await;
    assert!(left(&kit, single).await.is_empty());
    assert_eq!(refusal(&kit, single, Some(1)).await, "trial.subscribed");
    kit.db.cleanup().await;
}

#[tokio::test]
async fn одна_подписка_пробный_ложится_поверх_закончившейся() {
    let Some(kit) = kit().await else { return };
    set_multi(&kit, false).await;
    save(&kit, |_| {}).await;
    let id = client(&kit.services, 915).await;
    let tariff = standard(&kit.services).await;
    let paid = provision(&kit, id, &tariff, 30).await;
    {
        let mut conn = kit.services.store().conn().await.unwrap();
        conn.subscriptions()
            .set_autorenew(
                paid.id,
                AutoRenewState {
                    enabled: true,
                    ..paid.autorenew
                },
            )
            .await
            .unwrap();
    }
    let link = remna_user(&kit, &paid).await.subscription_url;
    finish(&kit, &paid).await;
    assert_eq!(left(&kit, id).await, [1, 2]);
    let trial = take(&kit, id, 1).await;
    assert_eq!(trial.id, paid.id);
    assert_eq!(trial.kind, SubscriptionKind::Trial);
    assert!(!trial.autorenew.enabled);
    assert_eq!(remna_user(&kit, &trial).await.subscription_url, link);
    assert_eq!(kit.remna.users().len(), 1);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn действующий_срок_в_панели_узлов_не_сокращается() {
    let Some(kit) = kit().await else { return };
    save(&kit, |_| {}).await;
    let id = client(&kit.services, 916).await;
    let first = take(&kit, id, 1).await;
    let ended = finish(&kit, &first).await;
    let mut user = remna_user(&kit, &ended).await;
    let until = whole_seconds(Utc::now() + Duration::days(40));
    user.expire_at = until;
    kit.remna.insert_user(user);
    let order_id = kit
        .services
        .checkout()
        .start_trial(id, Some(2))
        .await
        .unwrap();
    let outcome = kit.services.fulfillment().run(order_id).await.unwrap();
    assert!(
        !matches!(outcome, FulfillmentOutcome::Done { .. }),
        "{outcome:?}"
    );
    assert_eq!(remna_user(&kit, &ended).await.expire_at, until);
    assert!(left(&kit, id).await.is_empty());
    kit.db.cleanup().await;
}

#[tokio::test]
async fn купивший_до_пробного_берёт_варианты_после_подписки() {
    let Some(kit) = kit().await else { return };
    set_multi(&kit, true).await;
    save(&kit, |_| {}).await;
    let id = client(&kit.services, 917).await;
    let tariff = standard(&kit.services).await;
    let paid = provision(&kit, id, &tariff, 30).await;
    finish(&kit, &paid).await;
    assert_eq!(left(&kit, id).await, [1, 2]);
    let trial = take(&kit, id, 1).await;
    assert_ne!(trial.id, paid.id);
    finish(&kit, &trial).await;
    assert_eq!(left(&kit, id).await, [2]);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn отключённая_оператором_подписка_закрывает_пробный() {
    let Some(kit) = kit().await else { return };
    save(&kit, |_| {}).await;
    let id = client(&kit.services, 918).await;
    let first = take(&kit, id, 1).await;
    expire_in(
        &kit,
        &first,
        Utc::now() - Duration::hours(1),
        SubscriptionStatus::Disabled,
    )
    .await;
    assert!(left(&kit, id).await.is_empty());
    assert_eq!(refusal(&kit, id, Some(2)).await, "trial.disabled");
    kit.db.cleanup().await;
}

#[tokio::test]
async fn выключенный_вариант_не_предлагается() {
    let Some(kit) = kit().await else { return };
    save(&kit, |trial| trial.variants[1].enabled = false).await;
    let id = client(&kit.services, 919).await;
    assert_eq!(left(&kit, id).await, [1]);
    let first = take(&kit, id, 1).await;
    finish(&kit, &first).await;
    assert!(left(&kit, id).await.is_empty());
    save(&kit, |_| {}).await;
    assert_eq!(left(&kit, id).await, [2]);
    save(&kit, |trial| trial.enabled = false).await;
    assert!(left(&kit, id).await.is_empty());
    assert_eq!(refusal(&kit, id, Some(2)).await, "trial.disabled");
    kit.db.cleanup().await;
}
