use super::own::*;
use super::*;
use crate::checkout::testkit::*;
use crate::checkout::{Channel, CheckoutRequest, CheckoutResult};
use crate::device_links::LinkSource;
use crate::grace::tests::{lapsed, set_grace};
use chrono::Duration;
use sn_domain::order::OrderStatus;
use sn_domain::payment::PaymentStatus;
use sn_domain::settings::keys;
use sn_domain::subscription::SubscriptionKind;
use sn_payments::{PaymentRef, ProviderStatus, WebhookOutcome, WebhookReply};
use sn_remnawave::fake::Fault;

async fn put(kit: &Kit, key: &str, value: serde_json::Value) {
    {
        let mut conn = kit.services.store().conn().await.unwrap();
        conn.settings().set(key, &value, None).await.unwrap();
    }
    kit.services.reload().await.unwrap();
    kit.services.set_remna(Some(kit.remna.clone()));
}

async fn allow(kit: &Kit) {
    put(kit, keys::CLIENT_ACCESS, json!({ "self_delete": true })).await;
}

async fn paid_by_card(kit: &Kit) {
    put(kit, &keys::provider(TEST_PAY), json!({ "enabled": true })).await;
}

async fn ready() -> Option<Kit> {
    let kit = kit().await?;
    paid_by_card(&kit).await;
    allow(&kit).await;
    Some(kit)
}

async fn stored(kit: &Kit, id: SubscriptionId) -> Subscription {
    let mut conn = kit.services.store().conn().await.unwrap();
    conn.subscriptions().get(id).await.unwrap()
}

async fn number(kit: &Kit, sql: &str, id: i64) -> i64 {
    sqlx::query_scalar(sql)
        .bind(id)
        .fetch_one(kit.services.store().pool())
        .await
        .unwrap()
}

async fn shown(kit: &Kit, client: ClientId) -> Vec<SubscriptionId> {
    kit.services
        .subscriptions()
        .list_with_charges(client)
        .await
        .unwrap()
        .into_iter()
        .map(|v| v.subscription.id)
        .collect()
}

async fn delete(kit: &Kit, id: SubscriptionId, client: ClientId) -> ServiceResult<()> {
    kit.services
        .subscriptions()
        .delete_own(id, client, true)
        .await
}

fn code<T: std::fmt::Debug>(result: ServiceResult<T>) -> &'static str {
    result.unwrap_err().code()
}

async fn invoice(
    kit: &Kit,
    client: ClientId,
    tariff: &Tariff,
    subscription: &Subscription,
) -> sn_domain::payment::Payment {
    let result = kit
        .services
        .checkout()
        .start(
            client,
            &CheckoutRequest {
                cart: cart(tariff, 30, Some(subscription)),
                provider: TEST_PAY.into(),
                method: None,
                channel: Channel::Cabinet,
                return_url: None,
            },
        )
        .await
        .unwrap();
    let CheckoutResult::Redirect { payment_id, .. } = result else {
        panic!("{result:?}");
    };
    let mut conn = kit.services.store().conn().await.unwrap();
    conn.payments().by_public_id(payment_id).await.unwrap()
}

async fn pay(kit: &Kit, payment: &sn_domain::payment::Payment) {
    kit.services
        .inbox()
        .apply_outcome(
            TEST_PAY,
            &WebhookOutcome {
                event_key: format!("paid:{}", payment.id),
                payment: Some(PaymentRef::Payment(payment.id)),
                provider_txid: Some(format!("tp-{}", payment.id)),
                status: ProviderStatus::Paid,
                amount: Some(payment.amount),
                saved_method: None,
                reply: WebhookReply::ok(),
                signal: None,
            },
        )
        .await
        .unwrap();
}

#[tokio::test]
async fn чужую_подписку_не_переименовать_не_убрать_и_не_удалить() {
    let Some(kit) = ready().await else { return };
    let tariff = standard(&kit.services).await;
    let owner = client(&kit.services, 20_301).await;
    let stranger = client(&kit.services, 20_302).await;
    let held = provision(&kit, owner, &tariff, 90).await;
    let ops = kit.services.subscriptions();
    assert_eq!(
        code(ops.rename_own(held.id, stranger, "Моя").await),
        "not_found"
    );
    assert_eq!(
        code(ops.archive_own(held.id, stranger, true).await),
        "not_found"
    );
    assert_eq!(code(delete(&kit, held.id, stranger).await), "not_found");
    assert_eq!(stored(&kit, held.id).await, held);
    remna_user(&kit, &held).await;

    assert_eq!(
        ops.rename_own(held.id, owner, "  Семья ")
            .await
            .unwrap()
            .as_deref(),
        Some("Семья")
    );
    let named = stored(&kit, held.id).await;
    assert_eq!(
        named,
        Subscription {
            client_name: Some("Семья".into()),
            ..held.clone()
        }
    );
    assert_eq!(ops.rename_own(held.id, owner, " ").await.unwrap(), None);
    assert_eq!(stored(&kit, held.id).await, held);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn удаление_не_трогает_вторую_подписку_того_же_тарифа() {
    let Some(kit) = ready().await else { return };
    let tariff = standard(&kit.services).await;
    put(&kit, keys::MULTI_SUBSCRIPTIONS, json!({ "enabled": true })).await;
    let owner = client(&kit.services, 20_303).await;
    let first = provision(&kit, owner, &tariff, 90).await;
    let second = provision(&kit, owner, &tariff, 90).await;
    assert_ne!(first.id, second.id);
    let ops = kit.services.subscriptions();
    for id in [first.id, second.id] {
        ops.set_autorenew(id, true, None, Actor::Client(owner))
            .await
            .unwrap();
        kit.services
            .device_links()
            .issue(id, LinkSource::Cabinet)
            .await
            .unwrap();
    }
    let kept = stored(&kit, second.id).await;
    let kept_user = remna_user(&kit, &kept).await;
    let paid = number(
        &kit,
        "SELECT count(*) FROM payments WHERE client_id = $1",
        owner.0,
    )
    .await;

    assert_eq!(
        code(ops.delete_own(first.id, owner, false).await),
        DELETE_CONFIRM,
        "без согласия на потерю срока действующая остаётся"
    );
    remna_user(&kit, &first).await;
    delete(&kit, first.id, owner).await.unwrap();

    let gone = stored(&kit, first.id).await;
    assert!(gone.ended_at.is_some() && gone.deleted_by_client_at.is_some());
    assert!(!gone.autorenew.enabled);
    assert_eq!(gone.remna.as_ref().unwrap().short_uuid, None);
    assert!(
        kit.remna
            .user(first.remna.as_ref().unwrap().user_id)
            .is_none()
    );
    let links = "SELECT count(*) FROM device_links WHERE subscription_id = $1";
    assert_eq!(number(&kit, links, first.id.0).await, 0);
    assert_eq!(number(&kit, links, second.id.0).await, 1);
    assert_eq!(stored(&kit, second.id).await, kept);
    assert_eq!(remna_user(&kit, &kept).await, kept_user);
    assert_eq!(shown(&kit, owner).await, vec![second.id]);
    assert_eq!(
        number(
            &kit,
            "SELECT count(*) FROM payments WHERE client_id = $1",
            owner.0
        )
        .await,
        paid,
        "история оплат остаётся"
    );
    assert_eq!(code(delete(&kit, first.id, owner).await), "not_found");
    assert_eq!(
        code(ops.view(first.id, Actor::Client(owner), false).await),
        "not_found"
    );
    let mut conn = kit.services.store().conn().await.unwrap();
    let due = conn
        .subscriptions()
        .autorenew_due(
            moment(Duration::days(400)),
            moment(Duration::days(-1)),
            None,
            50,
        )
        .await
        .unwrap();
    assert_eq!(
        due.iter().map(|s| s.id).collect::<Vec<_>>(),
        vec![second.id]
    );
    drop(conn);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn выключенная_настройка_отключённая_подписка_и_молчащая_remnawave_не_дают_удалить() {
    let Some(kit) = kit().await else { return };
    paid_by_card(&kit).await;
    let tariff = standard(&kit.services).await;
    let owner = client(&kit.services, 20_304).await;
    let held = provision(&kit, owner, &tariff, 90).await;
    assert_eq!(code(delete(&kit, held.id, owner).await), DELETE_OFF);
    allow(&kit).await;

    let open = invoice(&kit, owner, &tariff, &held).await;
    for call in ["get_user", "delete_user"] {
        kit.remna.fail_on(call, Fault::Timeout);
        assert_eq!(
            code(delete(&kit, held.id, owner).await),
            DELETE_UNREACHABLE,
            "{call}"
        );
        assert_eq!(stored(&kit, held.id).await.ended_at, None);
    }
    {
        let mut conn = kit.services.store().conn().await.unwrap();
        assert_eq!(
            conn.payments()
                .by_public_id(open.public_id)
                .await
                .unwrap()
                .status,
            PaymentStatus::Pending,
            "счёт остался, раз подписка осталась"
        );
    }

    let user = held.remna.as_ref().unwrap().user_id;
    kit.remna.disable_user(user).await.unwrap();
    assert_eq!(code(delete(&kit, held.id, owner).await), DELETE_DISABLED);
    assert!(kit.remna.user(user).is_some());
    kit.remna.enable_user(user).await.unwrap();
    delete(&kit, held.id, owner).await.unwrap();
    kit.db.cleanup().await;
}

#[tokio::test]
async fn принятая_оплата_и_списание_не_дают_удалить() {
    let Some(kit) = ready().await else { return };
    let tariff = standard(&kit.services).await;
    let owner = client(&kit.services, 20_305).await;
    let held = provision(&kit, owner, &tariff, 90).await;
    let open = invoice(&kit, owner, &tariff, &held).await;
    let pool = kit.services.store().pool();
    sqlx::query("UPDATE payments SET method = 'autorenew' WHERE id = $1")
        .bind(open.id.0)
        .execute(pool)
        .await
        .unwrap();
    assert_eq!(code(delete(&kit, held.id, owner).await), DELETE_PAYING);
    sqlx::query("UPDATE payments SET method = 'card' WHERE id = $1")
        .bind(open.id.0)
        .execute(pool)
        .await
        .unwrap();
    pay(&kit, &open).await;
    assert_eq!(code(delete(&kit, held.id, owner).await), DELETE_PAYING);
    let before = stored(&kit, held.id).await.mirror.expire_at.unwrap();
    kit.services.fulfillment().run(open.order_id).await.unwrap();
    let after = stored(&kit, held.id).await;
    assert!(after.mirror.expire_at.unwrap() > before);
    delete(&kit, held.id, owner).await.unwrap();
    kit.db.cleanup().await;
}

#[tokio::test]
async fn счёт_отменяется_а_поздняя_оплата_возвращает_с_новой_ссылкой() {
    let Some(kit) = ready().await else { return };
    let tariff = standard(&kit.services).await;
    let owner = client(&kit.services, 20_306).await;
    let held = provision(&kit, owner, &tariff, 90).await;
    kit.services
        .subscriptions()
        .rename_own(held.id, owner, "Дача")
        .await
        .unwrap();
    let old = remna_user(&kit, &held).await;
    let open = invoice(&kit, owner, &tariff, &held).await;
    delete(&kit, held.id, owner).await.unwrap();
    assert_eq!(
        *kit.pay.canceled.lock().unwrap(),
        vec![format!("tp-{}", open.id)]
    );
    assert_eq!(
        order(&kit.services, open.order_id).await.status,
        OrderStatus::Canceled
    );

    pay(&kit, &open).await;
    let outcome = kit.services.fulfillment().run(open.order_id).await.unwrap();
    assert!(
        matches!(outcome, crate::fulfillment::FulfillmentOutcome::Done { .. }),
        "{outcome:?}"
    );
    let back = stored(&kit, held.id).await;
    assert_eq!((back.ended_at, back.deleted_by_client_at), (None, None));
    assert_eq!(back.client_name.as_deref(), Some("Дача"));
    assert!(!back.autorenew.enabled);
    let fresh = remna_user(&kit, &back).await;
    assert_ne!(
        fresh.short_uuid, old.short_uuid,
        "прежняя ссылка не оживает"
    );
    assert_ne!(fresh.vless_uuid, old.vless_uuid);
    let days = (back.mirror.expire_at.unwrap() - Utc::now()).num_days();
    assert!(
        (29..=30).contains(&days),
        "прежний остаток не возвращается: {days}"
    );
    assert_eq!(shown(&kit, owner).await, vec![held.id]);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn в_архив_только_закончившуюся_и_продление_возвращает() {
    let Some(kit) = ready().await else { return };
    let tariff = standard(&kit.services).await;
    let owner = client(&kit.services, 20_307).await;
    let held = provision(&kit, owner, &tariff, 90).await;
    let ops = kit.services.subscriptions();
    assert_eq!(
        code(ops.archive_own(held.id, owner, true).await),
        ARCHIVE_ACTIVE
    );
    ops.set_autorenew(held.id, true, None, Actor::Client(owner))
        .await
        .unwrap();
    let held = expire_in(
        &kit,
        &held,
        moment(Duration::days(-200)),
        SubscriptionStatus::Expired,
    )
    .await;
    ops.archive_own(held.id, owner, true).await.unwrap();
    let away = stored(&kit, held.id).await;
    assert!(away.archived_at.is_some());
    assert!(!away.autorenew.enabled, "из архива деньги не списываются");

    let mut conn = kit.services.store().conn().await.unwrap();
    assert!(
        conn.trials()
            .claim(
                owner,
                &[(sn_domain::client::IdentityKind::Telegram, "20307".into())]
            )
            .await
            .unwrap()
    );
    let ended = conn
        .subscriptions()
        .end_expired(moment(Duration::days(-90)), Utc::now(), 50)
        .await
        .unwrap();
    assert!(ended.is_empty(), "архив хранится без срока");
    drop(conn);

    let orders = number(
        &kit,
        "SELECT count(*) FROM orders WHERE client_id = $1",
        owner.0,
    )
    .await;
    ops.archive_own(held.id, owner, false).await.unwrap();
    assert_eq!(stored(&kit, held.id).await.archived_at, None);
    assert_eq!(
        number(
            &kit,
            "SELECT count(*) FROM orders WHERE client_id = $1",
            owner.0
        )
        .await,
        orders,
        "возврат ничего не оплачивает"
    );

    ops.archive_own(held.id, owner, true).await.unwrap();
    credit(&kit.services, owner, 10_000).await;
    let bought = buy_with_balance(&kit.services, owner, cart(&tariff, 30, Some(&held))).await;
    kit.services.fulfillment().run(bought.id).await.unwrap();
    let renewed = stored(&kit, held.id).await;
    assert_eq!(renewed.archived_at, None);
    assert!(renewed.mirror.expire_at.unwrap() > Utc::now());
    assert_eq!(
        renewed.remna.as_ref().unwrap().short_uuid,
        held.remna.as_ref().unwrap().short_uuid
    );
    kit.db.cleanup().await;
}

#[tokio::test]
async fn льготный_период_не_даёт_архив_и_закрывается_удалением() {
    let Some(kit) = ready().await else { return };
    set_grace(&kit, 2).await;
    let tariff = standard(&kit.services).await;
    let (owner, held) = lapsed(&kit, &tariff, 20_308).await;
    assert_eq!(
        crate::grace::grant_due(&kit.services, Utc::now())
            .await
            .unwrap(),
        1
    );
    let ops = kit.services.subscriptions();
    assert_eq!(
        code(ops.archive_own(held.id, owner, true).await),
        ARCHIVE_ACTIVE
    );
    ops.delete_own(held.id, owner, false).await.unwrap();
    let rows = crate::grace::tests::rows(&kit, held.id).await;
    assert_eq!(rows[0].0, "closed");
    kit.db.cleanup().await;
}

#[tokio::test]
async fn пробный_после_удаления_второй_раз_не_взять() {
    let Some(kit) = ready().await else { return };
    let tariff = standard(&kit.services).await;
    let checkout = kit.services.checkout();

    let bought = client(&kit.services, 20_309).await;
    assert!(checkout.trial_open(bought).await.unwrap());
    let held = provision(&kit, bought, &tariff, 90).await;
    delete(&kit, held.id, bought).await.unwrap();
    assert!(!checkout.trial_open(bought).await.unwrap());
    assert_eq!(code(checkout.start_trial(bought, None).await), "trial.used");

    let tried = client(&kit.services, 20_310).await;
    let order_id = checkout.start_trial(tried, None).await.unwrap();
    kit.services.fulfillment().run(order_id).await.unwrap();
    let order = order(&kit.services, order_id).await;
    let trial = subscription(&kit.services, &order).await;
    assert_eq!(trial.kind, SubscriptionKind::Trial);
    delete(&kit, trial.id, tried).await.unwrap();
    assert!(!checkout.trial_open(tried).await.unwrap());
    assert_eq!(code(checkout.start_trial(tried, None).await), "trial.used");
    kit.db.cleanup().await;
}

#[tokio::test]
async fn сверка_и_вебхук_не_возвращают_удалённую() {
    let Some(kit) = ready().await else { return };
    let tariff = standard(&kit.services).await;
    let owner = client(&kit.services, 20_311).await;
    let held = provision(&kit, owner, &tariff, 90).await;
    let user = remna_user(&kit, &held).await;
    delete(&kit, held.id, owner).await.unwrap();
    kit.remna.insert_user(user.clone());
    let sync = kit.services.remna_sync();
    sync.reconcile(50).await.unwrap();
    sync.refresh_user(user.id).await.unwrap();
    sync.refresh_subscription(held.id).await.unwrap();
    let after = stored(&kit, held.id).await;
    assert!(after.ended_at.is_some() && after.deleted_by_client_at.is_some());
    assert_eq!(after.remna.as_ref().unwrap().short_uuid, None);
    assert!(shown(&kit, owner).await.is_empty());
    kit.db.cleanup().await;
}
