use super::*;
use crate::checkout::testkit::*;
use sn_domain::subscription::{AutoRenewState, SubscriptionKind};
use sn_remnawave::fake::Fault;
use sn_store::NewSubscription;

const ADMIN: Actor = Actor::Admin(AdminId(1));

async fn gone(kit: &Kit, id: ClientId) -> bool {
    let mut conn = kit.services.store().conn().await.unwrap();
    matches!(conn.clients().get(id).await, Err(StoreError::NotFound(_)))
}

async fn deleted_entries(kit: &Kit, id: ClientId) -> Vec<serde_json::Value> {
    let mut conn = kit.services.store().conn().await.unwrap();
    conn.audit()
        .for_entity("client", id.0, 50)
        .await
        .unwrap()
        .into_iter()
        .filter(|record| record.action == "client.deleted")
        .map(|record| record.details)
        .collect()
}

async fn live(kit: &Kit, id: ClientId) -> usize {
    let mut conn = kit.services.store().conn().await.unwrap();
    conn.subscriptions()
        .by_client(id)
        .await
        .unwrap()
        .into_iter()
        .filter(|s| s.ended_at.is_none())
        .count()
}

async fn logins(kit: &Kit, id: ClientId) -> usize {
    let mut conn = kit.services.store().conn().await.unwrap();
    conn.clients().identities(id).await.unwrap().len()
}

fn codes(outcome: &BulkDelete) -> Vec<(ClientId, &'static str)> {
    outcome
        .failed
        .iter()
        .map(|(id, err)| (*id, err.code()))
        .collect()
}

#[tokio::test]
async fn отмеченные_удаляются_каждый_своей_записью_в_журнале() {
    let Some(kit) = kit().await else { return };
    let tariff = standard(&kit.services).await;
    let empty = client(&kit.services, 7_001).await;
    let subscribed = client(&kit.services, 7_002).await;
    let subscription = provision(&kit, subscribed, &tariff, 30).await;
    let user = remna_user(&kit, &subscription).await.id;
    let rich = client(&kit.services, 7_003).await;
    credit(&kit.services, rich, 15_000).await;
    let after_purchase = balance(&kit.services, subscribed).await;

    let preview = kit
        .services
        .clients()
        .delete_preview(&[empty, subscribed, rich, rich, ClientId(999_999)])
        .await
        .unwrap();
    assert_eq!(preview.requested, 4);
    assert_eq!(preview.found, 3);
    assert_eq!(preview.missing, vec![ClientId(999_999)]);
    assert_eq!(preview.remna_users, 1);
    assert_eq!(preview.active, 1);
    assert_eq!(preview.active_trial, 0);
    assert_eq!(preview.balance_clients, 2);
    assert_eq!(preview.balance.minor, 15_000 + after_purchase);
    assert_eq!(
        preview.paid_clients, 0,
        "оплата с баланса не считается оплатой"
    );
    assert_eq!(preview.autorenew, 0);

    let outcome = kit
        .services
        .clients()
        .delete_many(&[empty, subscribed, rich], ADMIN)
        .await
        .unwrap();
    assert_eq!(outcome.deleted, vec![empty, subscribed, rich]);
    assert!(outcome.failed.is_empty(), "{:?}", outcome.failed);
    assert!(kit.remna.user(user).is_none());
    for id in [empty, subscribed, rich] {
        assert!(gone(&kit, id).await);
        let entries = deleted_entries(&kit, id).await;
        assert_eq!(entries.len(), 1, "{entries:?}");
        assert_eq!(entries[0]["bulk"], true);
    }
    assert_eq!(
        deleted_entries(&kit, subscribed).await[0]["ended_subscriptions"],
        serde_json::json!([subscription.id])
    );

    let single = client(&kit.services, 7_004).await;
    kit.services.clients().delete(single, ADMIN).await.unwrap();
    let entries = deleted_entries(&kit, single).await;
    assert_eq!(entries.len(), 1);
    assert!(entries[0].get("bulk").is_none(), "{entries:?}");
    kit.db.cleanup().await;
}

#[tokio::test]
async fn сбой_remnawave_у_одного_не_оставляет_его_наполовину_удалённым() {
    let Some(kit) = kit().await else { return };
    let tariff = standard(&kit.services).await;
    let empty = client(&kit.services, 7_101).await;
    let broken = client(&kit.services, 7_102).await;
    let broken_sub = provision(&kit, broken, &tariff, 30).await;
    let broken_user = remna_user(&kit, &broken_sub).await.id;
    let next = client(&kit.services, 7_103).await;
    let next_sub = provision(&kit, next, &tariff, 30).await;
    let next_user = remna_user(&kit, &next_sub).await.id;

    kit.remna.fail_on("delete_user", Fault::ServerError);
    let outcome = kit
        .services
        .clients()
        .delete_many(&[empty, broken, next], ADMIN)
        .await
        .unwrap();
    assert_eq!(outcome.deleted, vec![empty, next]);
    assert_eq!(codes(&outcome), vec![(broken, "remnawave.unavailable")]);

    assert!(!gone(&kit, broken).await);
    assert_eq!(live(&kit, broken).await, 1);
    assert_eq!(logins(&kit, broken).await, 1);
    assert!(kit.remna.user(broken_user).is_some());
    assert!(deleted_entries(&kit, broken).await.is_empty());
    assert!(kit.remna.user(next_user).is_none());

    let again = kit
        .services
        .clients()
        .delete_many(&[broken], ADMIN)
        .await
        .unwrap();
    assert_eq!(again.deleted, vec![broken]);
    assert!(gone(&kit, broken).await);
    assert!(kit.remna.user(broken_user).is_none());
    kit.db.cleanup().await;
}

#[tokio::test]
async fn remnawave_не_отвечает_остальных_с_подпиской_не_трогаем() {
    let Some(kit) = kit().await else { return };
    let tariff = standard(&kit.services).await;
    let first = client(&kit.services, 7_201).await;
    provision(&kit, first, &tariff, 30).await;
    let second = client(&kit.services, 7_202).await;
    let second_sub = provision(&kit, second, &tariff, 30).await;
    let second_user = remna_user(&kit, &second_sub).await.id;
    let empty = client(&kit.services, 7_203).await;

    kit.remna.fail_on("delete_user", Fault::Timeout);
    let before = kit.remna.calls_of("delete_user").len();
    let outcome = kit
        .services
        .clients()
        .delete_many(&[first, second, empty], ADMIN)
        .await
        .unwrap();
    assert_eq!(outcome.deleted, vec![empty]);
    assert_eq!(
        codes(&outcome),
        vec![(first, "remnawave.unavailable"), (second, REMNA_SKIPPED)]
    );
    let skipped = outcome.failed[1].1.to_string();
    assert!(skipped.contains("не удаляли"), "{skipped}");
    assert_eq!(kit.remna.calls_of("delete_user").len() - before, 1);
    assert!(kit.remna.user(second_user).is_some());
    assert_eq!(live(&kit, second).await, 1);
    assert!(!gone(&kit, first).await);
    assert!(!gone(&kit, second).await);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn подписка_появилась_во_время_удаления_клиент_остаётся() {
    let Some(kit) = kit().await else { return };
    let tariff = standard(&kit.services).await;
    let id = client(&kit.services, 7_301).await;
    provision(&kit, id, &tariff, 30).await;
    let store = kit.services.store().clone();
    kit.remna.after_delete(move |_| {
        let store = store.clone();
        Box::pin(async move {
            let mut conn = store.conn().await.unwrap();
            conn.subscriptions()
                .create(&NewSubscription {
                    client_id: id,
                    tariff_id: None,
                    kind: SubscriptionKind::Manual,
                    extra_devices: 0,
                    autorenew: AutoRenewState::default(),
                })
                .await
                .unwrap();
        })
    });

    let outcome = kit
        .services
        .clients()
        .delete_many(&[id], ADMIN)
        .await
        .unwrap();
    assert!(outcome.deleted.is_empty());
    assert_eq!(codes(&outcome), vec![(id, SUBSCRIPTION_APPEARED)]);
    assert!(!gone(&kit, id).await);
    assert_eq!(live(&kit, id).await, 1);
    assert_eq!(logins(&kit, id).await, 1);
    assert!(deleted_entries(&kit, id).await.is_empty());

    let again = kit
        .services
        .clients()
        .delete_many(&[id], ADMIN)
        .await
        .unwrap();
    assert_eq!(again.deleted, vec![id]);
    assert!(gone(&kit, id).await);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn за_раз_не_больше_предела_и_без_повторов() {
    let Some(kit) = kit().await else { return };
    let clients = kit.services.clients();
    let err = clients.delete_many(&[], ADMIN).await.unwrap_err();
    assert_eq!(err.code(), BULK_LIMIT);
    let many: Vec<ClientId> = (1..=DELETE_BATCH_MAX as i64 + 1).map(ClientId).collect();
    let err = clients.delete_many(&many, ADMIN).await.unwrap_err();
    assert_eq!(err.code(), BULK_LIMIT);
    let err = clients
        .delete_preview(
            &(1..=DELETE_PREVIEW_MAX as i64 + 1)
                .map(ClientId)
                .collect::<Vec<_>>(),
        )
        .await
        .unwrap_err();
    assert_eq!(err.code(), BULK_LIMIT);

    let id = client(&kit.services, 7_401).await;
    let mut repeated = vec![id; DELETE_BATCH_MAX + 5];
    repeated.push(ClientId(999_999));
    let outcome = clients.delete_many(&repeated, ADMIN).await.unwrap();
    assert_eq!(outcome.deleted, vec![id]);
    assert_eq!(codes(&outcome), vec![(ClientId(999_999), "not_found")]);
    assert_eq!(deleted_entries(&kit, id).await.len(), 1);
    kit.db.cleanup().await;
}
