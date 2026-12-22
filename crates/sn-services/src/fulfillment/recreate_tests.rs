use super::*;
use crate::checkout::testkit::*;
use crate::clients::GrantRequest;
use sn_domain::ids::AdminId;
use sn_domain::subscription::SubscriptionStatus;
use sn_domain::tariff::Tariff;
use sn_remnawave::fake::{Fault, sample_user};

const ADMIN: Actor = Actor::Admin(AdminId(1));

struct Gone {
    client_id: ClientId,
    tariff: Tariff,
    subscription: Subscription,
    user: RemnaUser,
}

async fn stored(kit: &Kit, id: SubscriptionId) -> Subscription {
    let mut conn = kit.services.store().conn().await.unwrap();
    conn.subscriptions().get(id).await.unwrap()
}

async fn user_of(kit: &Kit, id: SubscriptionId) -> RemnaUser {
    remna_user(kit, &stored(kit, id).await).await
}

async fn missing_since(kit: &Kit, id: SubscriptionId) -> Option<DateTime<Utc>> {
    let mut conn = kit.services.store().conn().await.unwrap();
    conn.subscriptions().missing_since(id).await.unwrap()
}

async fn sync(kit: &Kit, id: SubscriptionId) -> bool {
    let sync = kit.services.remna_sync();
    sync.refresh_subscription(id).await.unwrap()
}

async fn remove_user(kit: &Kit, subscription: &Subscription) -> RemnaUser {
    let user = remna_user(kit, subscription).await;
    kit.remna.delete_user(user.id).await.unwrap();
    assert!(!sync(kit, subscription.id).await);
    assert!(missing_since(kit, subscription.id).await.is_some());
    user
}

async fn gone(kit: &Kit, telegram_id: i64) -> Gone {
    let client_id = client(&kit.services, telegram_id).await;
    let tariff = standard(&kit.services).await;
    let subscription = provision(kit, client_id, &tariff, 30).await;
    assert!(sync(kit, subscription.id).await);
    let user = remove_user(kit, &subscription).await;
    Gone {
        client_id,
        tariff,
        subscription,
        user,
    }
}

async fn renewal(kit: &Kit, gone: &Gone) -> Order {
    let cart = cart(&gone.tariff, 30, Some(&gone.subscription));
    buy_with_balance(&kit.services, gone.client_id, cart).await
}

async fn deliver(kit: &Kit, order: OrderId) {
    let outcome = kit.services.fulfillment().run(order).await.unwrap();
    assert!(
        matches!(outcome, FulfillmentOutcome::Done { .. }),
        "{outcome:?}"
    );
}

async fn renewed(kit: &Kit, gone: &Gone) -> RemnaUser {
    let order = renewal(kit, gone).await;
    deliver(kit, order.id).await;
    let subscription = stored(kit, gone.subscription.id).await;
    let user = remna_user(kit, &subscription).await;
    assert_ne!(user.id, gone.user.id);
    assert_eq!(user.username, gone.user.username);
    assert_eq!(user.description, gone.user.description);
    assert_eq!(
        subscription.remna.unwrap().short_uuid,
        Some(user.short_uuid.clone())
    );
    user
}

fn sent(kit: &Kit) -> Vec<[bool; 4]> {
    let requests = kit.remna.calls_of("create_user");
    requests
        .iter()
        .map(|request| {
            ["shortUuid", "vlessUuid", "trojanPassword", "ssPassword"]
                .map(|field| request.get(field).is_some_and(|value| !value.is_null()))
        })
        .collect()
}

const BARE: [bool; 4] = [false; 4];
const LINK: [bool; 4] = [true, false, false, false];
const LINK_AND_KEYS: [bool; 4] = [true; 4];

#[tokio::test]
async fn после_удаления_пользователя_оплата_возвращает_прежние_ссылку_и_ключи() {
    let Some(kit) = kit().await else { return };
    let gone = gone(&kit, 3_101).await;
    let user = renewed(&kit, &gone).await;
    assert_eq!(user.short_uuid, gone.user.short_uuid);
    assert_eq!(user.subscription_url, gone.user.subscription_url);
    assert_eq!(user.keys(), gone.user.keys());
    assert_eq!(kit.remna.users().len(), 1);
    assert_eq!(sent(&kit), [BARE, LINK_AND_KEYS]);
    assert_eq!(missing_since(&kit, gone.subscription.id).await, None);

    let paid = renewal(&kit, &gone).await;
    deliver(&kit, paid.id).await;
    let again = user_of(&kit, gone.subscription.id).await;
    assert_eq!((again.id, &again.short_uuid), (user.id, &user.short_uuid));
    assert_eq!(kit.remna.calls_of("create_user").len(), 2);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn выдача_дней_администратором_возвращает_прежнюю_ссылку() {
    let Some(kit) = kit().await else { return };
    let gone = gone(&kit, 3_102).await;
    let request = GrantRequest {
        custom_traffic: None,
        tariff_id: gone.tariff.id,
        period_id: None,
        days: Some(7),
        subscription_id: Some(gone.subscription.id),
        note: None,
    };
    let clients = kit.services.clients();
    let granted = clients
        .grant(gone.client_id, &request, ADMIN)
        .await
        .unwrap();
    let order = order_by_public_id(&kit.services, granted.order_id).await;
    deliver(&kit, order.id).await;
    let user = user_of(&kit, gone.subscription.id).await;
    assert_eq!(user.short_uuid, gone.user.short_uuid);
    assert_eq!(user.keys(), gone.user.keys());
    assert_eq!(kit.remna.users().len(), 1);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn автопродление_возвращает_прежнюю_ссылку() {
    let Some(kit) = kit().await else { return };
    let client_id = client(&kit.services, 3_110).await;
    let tariff = standard(&kit.services).await;
    let bought = provision(&kit, client_id, &tariff, 90).await;
    let soon = moment(chrono::Duration::hours(12));
    let subscription = expire_in(&kit, &bought, soon, SubscriptionStatus::Active).await;
    assert!(sync(&kit, subscription.id).await);
    let user = remove_user(&kit, &subscription).await;
    let now = kit.services.now();
    let report = kit.services.autorenew().run_due(now).await.unwrap();
    assert_eq!(report.charged, 1);
    let orders = {
        let mut conn = kit.services.store().conn().await.unwrap();
        let mut repo = conn.orders();
        let page = repo.for_client(client_id, Default::default()).await;
        page.unwrap().items
    };
    let renewals = orders.iter().filter(|o| o.kind == OrderKind::Renewal);
    let ids: Vec<OrderId> = renewals.map(|order| order.id).collect();
    assert_eq!(ids.len(), 1);
    deliver(&kit, ids[0]).await;
    let after = user_of(&kit, subscription.id).await;
    assert_eq!(after.short_uuid, user.short_uuid);
    assert_eq!(after.keys(), user.keys());
    assert_eq!(kit.remna.users().len(), 1);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn без_сохранённых_ключей_возвращается_одна_ссылка() {
    let Some(kit) = kit().await else { return };
    let client_id = client(&kit.services, 3_103).await;
    let tariff = standard(&kit.services).await;
    let subscription = provision(&kit, client_id, &tariff, 30).await;
    let user = remove_user(&kit, &subscription).await;
    let gone = Gone {
        client_id,
        tariff,
        subscription,
        user,
    };
    let user = renewed(&kit, &gone).await;
    assert_eq!(user.short_uuid, gone.user.short_uuid);
    assert_eq!(sent(&kit), [BARE, LINK]);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn ключи_от_прошлой_ссылки_не_возвращаются() {
    let Some(kit) = kit().await else { return };
    let client_id = client(&kit.services, 3_104).await;
    let tariff = standard(&kit.services).await;
    let subscription = provision(&kit, client_id, &tariff, 30).await;
    assert!(sync(&kit, subscription.id).await);
    let first = remna_user(&kit, &subscription).await;
    kit.services
        .subscriptions()
        .reissue_link(subscription.id, ADMIN)
        .await
        .unwrap();
    let subscription = stored(&kit, subscription.id).await;
    let user = remove_user(&kit, &subscription).await;
    assert_ne!(user.short_uuid, first.short_uuid);
    let gone = Gone {
        client_id,
        tariff,
        subscription,
        user,
    };
    let user = renewed(&kit, &gone).await;
    assert_eq!(user.short_uuid, gone.user.short_uuid);
    assert_ne!(user.keys(), first.keys());
    assert_eq!(sent(&kit), [BARE, LINK]);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn занятый_код_даёт_новую_ссылку_и_не_мешает_заказу() {
    let Some(kit) = kit().await else { return };
    let gone = gone(&kit, 3_105).await;
    let mut stranger = sample_user(900, "stranger");
    stranger.short_uuid = gone.user.short_uuid.clone();
    stranger.description = Some("чужой".into());
    kit.remna.insert_user(stranger.clone());
    let user = renewed(&kit, &gone).await;
    assert_ne!(user.short_uuid, gone.user.short_uuid);
    assert_ne!(user.keys(), gone.user.keys());
    assert_eq!(sent(&kit), [BARE, BARE]);
    assert_eq!(kit.remna.user(stranger.id), Some(stranger));
    assert_eq!(kit.remna.users().len(), 2);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn код_занятый_в_последний_момент_не_мешает_заказу() {
    let Some(kit) = kit().await else { return };
    let gone = gone(&kit, 3_106).await;
    let mut stranger = sample_user(900, "stranger");
    stranger.short_uuid = gone.user.short_uuid.clone();
    kit.remna.insert_user(stranger);
    kit.remna
        .fail_on("get_user_by_short_uuid", Fault::Forbidden);
    let user = renewed(&kit, &gone).await;
    assert_ne!(user.short_uuid, gone.user.short_uuid);
    assert_eq!(sent(&kit), [BARE, LINK_AND_KEYS, LINK, BARE]);
    assert_eq!(kit.remna.users().len(), 2);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn занятые_ключи_не_меняют_ссылку() {
    let Some(kit) = kit().await else { return };
    let gone = gone(&kit, 3_107).await;
    let mut stranger = sample_user(900, "stranger");
    stranger.vless_uuid = gone.user.vless_uuid.clone();
    kit.remna.insert_user(stranger);
    let user = renewed(&kit, &gone).await;
    assert_eq!(user.short_uuid, gone.user.short_uuid);
    assert_ne!(user.keys(), gone.user.keys());
    assert_eq!(sent(&kit), [BARE, LINK_AND_KEYS, LINK]);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn потерянный_ответ_при_создании_заново_не_меняет_ссылку() {
    let Some(kit) = kit().await else { return };
    let gone = gone(&kit, 3_108).await;
    let order = renewal(&kit, &gone).await;
    kit.remna.fail_on("create_user", Fault::TimeoutAfterApply);
    let first = kit.services.fulfillment().run(order.id).await.unwrap();
    assert!(
        matches!(first, FulfillmentOutcome::Retry { .. }),
        "{first:?}"
    );
    let made = kit.remna.users();
    assert_eq!(made.len(), 1);
    deliver(&kit, order.id).await;
    let user = user_of(&kit, gone.subscription.id).await;
    assert_eq!(user.id, made[0].id);
    assert_eq!(user.short_uuid, gone.user.short_uuid);
    assert_eq!(user.keys(), gone.user.keys());
    assert_eq!(kit.remna.users().len(), 1);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn новой_подписке_ссылку_и_ключи_выбирает_remnawave() {
    let Some(kit) = kit().await else { return };
    let client_id = client(&kit.services, 3_109).await;
    let tariff = standard(&kit.services).await;
    provision(&kit, client_id, &tariff, 30).await;
    assert_eq!(sent(&kit), [BARE]);
    assert!(kit.remna.calls_of("get_user_by_short_uuid").is_empty());
    kit.db.cleanup().await;
}
