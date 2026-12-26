use super::*;
use crate::app_api::{Deletion, DeletionRequest, FREE_BATCH, FREE_BUDGET, FreeRun};
use crate::fulfillment::name_base;
use futures_util::future::join_all;
use sn_domain::ClientId;
use sn_domain::subscription::{
    Subscription, SubscriptionStatus, remna_free_description, remna_free_name,
    remna_free_spare_name,
};
use sn_domain::traffic::{GIB, TrafficStrategy};
use sn_remnawave::fake::{panel_time, sample_device, sample_user};
use sn_remnawave::{RemnaUser, UserStatus};
use sn_store::{AppFree, AppFreeStatus};

const LIMIT: u64 = 20 * GIB;
const IP: &str = "203.0.113.5";

fn terms() -> serde_json::Value {
    serde_json::json!({
        "trial_days": 5,
        "trial_traffic_gb": 0,
        "free": true,
        "free_squad": squad(2).0.to_string(),
    })
}

fn with(key: &str, value: serde_json::Value) -> serde_json::Value {
    let mut config = terms();
    config[key] = value;
    config
}

async fn free_kit() -> Option<Kit> {
    let kit = app_kit().await?;
    configure(&kit, terms()).await;
    Some(kit)
}

async fn status(kit: &Kit, client: ClientId) -> AppStatus {
    kit.services.app_api().status(client, None).await.unwrap()
}

async fn held(kit: &Kit, client: ClientId) -> Subscription {
    kit.services
        .app_api()
        .main_of(client)
        .await
        .unwrap()
        .unwrap()
}

async fn finish(kit: &Kit, client: ClientId, at: DateTime<Utc>) {
    let main = held(kit, client).await;
    expire_in(kit, &main, at, SubscriptionStatus::Expired).await;
}

async fn row(kit: &Kit, client: ClientId) -> AppFree {
    let mut conn = kit.services.store().conn().await.unwrap();
    conn.app_free().get(client).await.unwrap().unwrap()
}

async fn age(kit: &Kit, client: ClientId, by: Duration) {
    let mut conn = kit.services.store().conn().await.unwrap();
    sqlx::query(
        "UPDATE app_free_access SET entered_at = entered_at - $2, retry_at = retry_at - $2, \
         period_started_at = period_started_at - $2, refresh_at = refresh_at - $2 WHERE client_id = $1",
    )
    .bind(client.0)
    .bind(Duration::microseconds(by.num_microseconds().unwrap()))
    .execute(conn.conn())
    .await
    .unwrap();
}

async fn gift_over(kit: &Kit, client: ClientId, at: DateTime<Utc>) {
    age(kit, client, Utc::now() - at + Duration::days(5)).await;
    finish(kit, client, at).await;
}

async fn tend(kit: &Kit) -> FreeRun {
    kit.services
        .app_api()
        .tend_free(FREE_BATCH, FREE_BUDGET)
        .await
        .unwrap()
}

fn free_users(kit: &Kit) -> Vec<RemnaUser> {
    kit.remna
        .users()
        .into_iter()
        .filter(|user| user.tag.as_deref() == Some("FREE"))
        .collect()
}

fn free_user(kit: &Kit) -> RemnaUser {
    let found = free_users(kit);
    assert_eq!(found.len(), 1, "{found:?}");
    found.into_iter().next().unwrap()
}

fn spend(kit: &Kit, bytes: u64) {
    let mut user = free_user(kit);
    user.user_traffic.used_traffic_bytes = i64::try_from(bytes).unwrap();
    user.status = match bytes >= LIMIT {
        true => UserStatus::Limited,
        false => UserStatus::Active,
    };
    kit.remna.insert_user(user);
}

fn squads_of(user: &RemnaUser) -> Vec<Uuid> {
    user.active_internal_squads.iter().map(|s| s.uuid).collect()
}

async fn guest_on_free(kit: &Kit, ended: DateTime<Utc>) -> ClientId {
    let guest = enter(kit, DEVICE, IP).await;
    let client = guest.login.principal.client_id;
    gift_over(kit, client, ended).await;
    let state = status(kit, client).await;
    assert_eq!(state.subscription.status, "free");
    client
}

#[tokio::test]
async fn после_подарка_приложение_само_переходит_на_бесплатный_доступ() {
    let Some(kit) = free_kit().await else { return };
    let guest = enter(&kit, DEVICE, IP).await;
    let client = guest.login.principal.client_id;
    let gift = &guest.status.subscription;
    assert_eq!(
        (
            gift.status,
            gift.trial_duration_hours,
            gift.traffic_limit_bytes
        ),
        ("trial", 120, 0)
    );
    assert_eq!(gift.free, None);
    let shown = serde_json::to_value(gift).unwrap();
    assert!(shown.get("free").is_none(), "{shown}");
    assert_eq!(kit.remna.users().len(), 1);
    assert_eq!(row(&kit, client).await.status, AppFreeStatus::Idle);

    let ended = panel_time(Utc::now() - Duration::hours(2));
    gift_over(&kit, client, ended).await;
    let device = DeviceId::parse(DEVICE).unwrap();
    let state = kit
        .services
        .app_api()
        .status(client, Some(&device))
        .await
        .unwrap();
    let subscription = &state.subscription;
    assert_eq!(subscription.status, "free");
    assert_eq!(
        (subscription.expires_at, subscription.tariff.as_ref()),
        (None, None)
    );
    assert_eq!(subscription.trial_ends_at, gift.trial_ends_at);
    assert_eq!(
        (
            subscription.traffic_used_bytes,
            subscription.traffic_limit_bytes
        ),
        (0, LIMIT)
    );
    let free = subscription.free.clone().unwrap();
    assert_eq!(
        (
            free.traffic_limit_bytes,
            free.traffic_used_bytes,
            free.traffic_left_bytes,
            free.period_hours
        ),
        (LIMIT, 0, LIMIT, 720)
    );
    assert_eq!(free.period_started_at, ended);
    assert_eq!(free.refresh_at, ended + Duration::days(30));
    assert_eq!(state.vpn_profile.status, "active");
    assert_eq!(state.vpn_profile.device_limit, Some(1));
    assert!(state.vpn_profile.config.is_some());
    assert_ne!(
        state.vpn_profile.config, guest.status.vpn_profile.config,
        "у бесплатного доступа своя ссылка"
    );

    let user = free_user(&kit);
    assert_eq!(squads_of(&user), vec![squad(2).0]);
    assert_eq!(user.traffic_limit_bytes, i64::try_from(LIMIT).unwrap());
    assert_eq!(user.traffic_limit_strategy, TrafficStrategy::NoReset);
    assert_eq!(user.hwid_device_limit, Some(1));
    assert_eq!(
        user.description.as_deref(),
        Some(remna_free_description(state.user_id).as_str())
    );
    assert_eq!((user.telegram_id, user.email.as_deref()), (None, None));
    assert_eq!(user.expire_at, free.refresh_at + Duration::days(3));
    let devices: Vec<String> = kit
        .remna
        .devices(user.id)
        .into_iter()
        .map(|device| device.hwid)
        .collect();
    assert_eq!(devices, vec![DEVICE.to_string()]);

    let writes = |kit: &Kit| {
        let calls = kit.remna.calls();
        [
            "create_user",
            "update_user",
            "create_user_device",
            "internal_squads",
        ]
        .map(|method| calls.iter().filter(|call| *call == method).count())
    };
    enter(&kit, DEVICE, IP).await;
    assert!(row(&kit, client).await.bound_at.is_some());
    let before = writes(&kit);
    let again = enter(&kit, DEVICE, IP).await;
    assert!(!again.created);
    assert_eq!(again.status.subscription, state.subscription);
    assert_eq!(again.status.vpn_profile, state.vpn_profile);
    assert_eq!(writes(&kit), before, "повторный вход ничего не меняет");
    assert_eq!(tend(&kit).await, FreeRun::default());
    assert_eq!(count(&kit, "orders").await, 1, "подарок один");
    kit.db.cleanup().await;
}

#[tokio::test]
async fn трафик_заканчивается_и_возвращается_по_личной_дате() {
    let Some(kit) = free_kit().await else { return };
    let ended = panel_time(Utc::now() - Duration::hours(2));
    let client = guest_on_free(&kit, ended).await;
    spend(&kit, LIMIT + 5);
    let empty = status(&kit, client).await;
    assert_eq!(empty.subscription.status, "free");
    assert_eq!(empty.vpn_profile.status, "limited");
    assert!(empty.vpn_profile.config.is_some());
    let free = empty.subscription.free.unwrap();
    assert_eq!(
        (free.traffic_used_bytes, free.traffic_left_bytes),
        (LIMIT + 5, 0)
    );
    assert_eq!(tend(&kit).await, FreeRun::default(), "дата ещё не пришла");

    let month = Duration::days(30) - Duration::hours(1);
    finish(&kit, client, ended - month).await;
    age(&kit, client, month).await;
    assert_eq!(tend(&kit).await.settled, 1);
    let user = free_user(&kit);
    assert_eq!(user.user_traffic.used_traffic_bytes, 0);
    assert_eq!(user.status, UserStatus::Active);
    let fresh = row(&kit, client).await.period.unwrap();
    assert_eq!(fresh.started_at, ended - month + Duration::days(30));
    assert_eq!(fresh.refresh_at, fresh.started_at + Duration::days(30));
    assert_eq!(user.expire_at, fresh.refresh_at + Duration::days(3));
    assert_eq!(tend(&kit).await, FreeRun::default());
    let full = status(&kit, client).await.subscription.free.unwrap();
    assert_eq!(full.traffic_left_bytes, LIMIT);

    spend(&kit, 5 * GIB);
    let away = Duration::days(95);
    finish(&kit, client, ended - month - away).await;
    age(&kit, client, away).await;
    let state = status(&kit, client).await.subscription.free.unwrap();
    assert_eq!(
        (state.traffic_used_bytes, state.traffic_left_bytes),
        (0, LIMIT),
        "остаток не переносится"
    );
    let first = fresh.started_at - away;
    assert_eq!(
        state.period_started_at,
        first + Duration::days(90),
        "дата считается от личного начала"
    );
    assert!(state.refresh_at > Utc::now());
    kit.db.cleanup().await;
}

#[tokio::test]
async fn покупка_снимает_ограничения_а_после_неё_новые_тридцать_суток() {
    let Some(kit) = free_kit().await else { return };
    let single = plan_for(&kit, "Одно устройство", 1).await;
    let client = guest_on_free(&kit, panel_time(Utc::now() - Duration::days(10))).await;
    spend(&kit, 7 * GIB);
    let gift_link = status(&kit, client).await.vpn_profile.config;
    let app = kit.services.app_api();
    let paying = app.pay(client, &buy(&single, 30), None).await.unwrap();
    let waiting = status(&kit, client).await;
    assert_eq!(
        waiting.subscription.status, "free",
        "до оплаты всё по-прежнему"
    );
    mark_paid(&kit, paying.payment_id.unwrap()).await;
    deliver(&kit, paying.order_id).await;
    let paid = app
        .payment(client, &paying.order_id.to_string())
        .await
        .unwrap();
    let premium = paid.subscription.unwrap();
    assert_eq!((premium.status, premium.free), ("active", None));
    assert_eq!(premium.traffic_limit_bytes, 0);
    assert_ne!(paid.vpn_profile.unwrap().config, gift_link);

    assert_eq!(row(&kit, client).await.status, AppFreeStatus::Stopping);
    assert_eq!(
        free_user(&kit).status,
        UserStatus::Active,
        "бесплатный доступ не рвётся, пока приложение берёт новую ссылку"
    );
    assert_eq!(tend(&kit).await, FreeRun::default());
    age(&kit, client, Duration::minutes(11)).await;
    assert_eq!(tend(&kit).await.stopped, 1);
    assert_eq!(free_user(&kit).status, UserStatus::Disabled);
    assert_eq!(row(&kit, client).await.status, AppFreeStatus::Paused);
    assert_eq!(status(&kit, client).await.subscription.status, "active");
    assert_eq!(tend(&kit).await, FreeRun::default());

    let before = free_user(&kit);
    let ended = panel_time(Utc::now() - Duration::minutes(5));
    finish(&kit, client, ended).await;
    let back = status(&kit, client).await;
    assert_eq!(back.subscription.status, "free");
    assert_eq!(back.vpn_profile.config, gift_link);
    let free = back.subscription.free.unwrap();
    assert_eq!(free.period_started_at, ended);
    assert_eq!(free.refresh_at, ended + Duration::days(30));
    assert_eq!(free.traffic_left_bytes, LIMIT);
    let after = free_user(&kit);
    assert_eq!((after.id, after.status), (before.id, UserStatus::Active));
    assert!(!back.subscription.trial_available);
    let trials: i64 = {
        let mut conn = kit.services.store().conn().await.unwrap();
        sqlx::query_scalar("SELECT count(*) FROM orders WHERE kind = 'trial'")
            .fetch_one(conn.conn())
            .await
            .unwrap()
    };
    assert_eq!(trials, 1, "второго подарка нет");
    kit.db.cleanup().await;
}

#[tokio::test]
async fn старый_клиент_в_приложении_сразу_на_бесплатном_доступе() {
    let Some(kit) = free_kit().await else { return };
    let before = Utc::now();
    let newcomer = client(&kit.services, 5_001).await;
    assert_eq!(count(&kit, "app_free_access").await, 0);
    let state = status(&kit, newcomer).await;
    assert_eq!(state.user_type, UserType::Account);
    assert_eq!(state.subscription.status, "free");
    assert_eq!(state.vpn_profile.device_limit, Some(1));
    assert!(state.subscription.free.unwrap().period_started_at >= before);

    let family = plan_for(&kit, "Три устройства", 3).await;
    let holder = client(&kit.services, 5_002).await;
    let paid = provision(&kit, holder, &family, 30).await;
    let premium = paid.remna.clone().unwrap().user_id;
    let long_ago = Utc::now() - Duration::days(50);
    for (step, hwid) in ["phone-000001", "tablet-00002", "laptop-00003"]
        .into_iter()
        .enumerate()
    {
        let mut device = sample_device(premium, hwid, long_ago);
        device.updated_at = long_ago + Duration::hours(i64::try_from(step).unwrap());
        kit.remna.add_device(device);
    }
    assert_eq!(status(&kit, holder).await.subscription.status, "active");
    finish(&kit, holder, panel_time(Utc::now() - Duration::days(40))).await;
    let state = status(&kit, holder).await;
    assert_eq!(state.subscription.status, "free");
    assert_eq!(state.vpn_profile.device_limit, Some(3));
    let free = state.subscription.free.unwrap();
    assert!(
        free.period_started_at >= before,
        "подписка кончилась до входа в приложение, период идёт со входа"
    );
    let app = kit.services.app_api();
    let current = DeviceId::parse("phone-000001").unwrap();
    let list = app.devices(holder, Some(&current)).await.unwrap();
    assert_eq!((list.limit, list.used), (Some(3), 3));
    let free_id = row(&kit, holder).await.remna.unwrap().user_id;
    assert_ne!(free_id, premium);
    app.remove_device(holder, "tablet-00002").await.unwrap();
    assert_eq!(kit.remna.devices(free_id).len(), 2);
    assert_eq!(
        kit.remna.devices(premium).len(),
        3,
        "прежняя подписка не тронута"
    );
    assert_eq!(
        code(app.remove_device(holder, "tablet-00002").await),
        "not_found"
    );
    let added = app
        .add_device(holder, "new-phone-0001", &info())
        .await
        .unwrap();
    assert_eq!(added.status, Registered::Registered);
    assert_eq!(kit.remna.devices(free_id).len(), 3);
    let refusal = refused(app.add_device(holder, "new-phone-0002", &info()).await);
    assert_eq!(
        (refusal.status, refusal.code.as_ref()),
        (409, "device_limit_reached")
    );
    kit.db.cleanup().await;
}

#[tokio::test]
async fn выключение_и_блокировка_останавливают_бесплатный_доступ() {
    let Some(kit) = free_kit().await else { return };
    let client = guest_on_free(&kit, panel_time(Utc::now() - Duration::days(3))).await;
    spend(&kit, 4 * GIB);
    let period = row(&kit, client).await.period;

    configure(&kit, with("free", false.into())).await;
    let off = status(&kit, client).await;
    assert_eq!(off.subscription.status, "expired");
    assert_eq!(off.subscription.free, None);
    assert_eq!(tend(&kit).await.stopped, 1);
    assert_eq!(free_user(&kit).status, UserStatus::Disabled);
    assert_eq!(tend(&kit).await, FreeRun::default());

    configure(&kit, terms()).await;
    let on = status(&kit, client).await;
    assert_eq!(on.subscription.free.unwrap().traffic_used_bytes, 4 * GIB);
    assert_eq!(row(&kit, client).await.period, period, "период прежний");
    assert_eq!(free_user(&kit).status, UserStatus::Active);

    let by = Actor::Admin(admin(&kit).await);
    kit.services.set_remna(Some(kit.remna.clone()));
    let clients = kit.services.clients();
    clients.block(client, None, by).await.unwrap();
    assert_eq!(tend(&kit).await.stopped, 1);
    assert_eq!(free_user(&kit).status, UserStatus::Disabled);
    clients.unblock(client, by).await.unwrap();
    let back = status(&kit, client).await;
    assert_eq!(back.subscription.status, "free");
    assert_eq!(free_user(&kit).status, UserStatus::Active);
    assert_eq!(row(&kit, client).await.period, period);

    kit.services
        .modules()
        .set_enabled(kit.services.store(), ModuleId::AppApi, false, None)
        .await
        .unwrap();
    assert_eq!(tend(&kit).await.stopped, 1, "модуль выключен целиком");
    assert_eq!(free_user(&kit).status, UserStatus::Disabled);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn отключённый_в_remnawave_остаётся_отключённым() {
    let Some(kit) = free_kit().await else { return };
    let ended = panel_time(Utc::now() - Duration::hours(1));
    let client = guest_on_free(&kit, ended).await;
    let mut user = free_user(&kit);
    user.status = UserStatus::Disabled;
    kit.remna.insert_user(user);
    let state = status(&kit, client).await;
    assert_eq!(state.vpn_profile.status, "disabled");
    let month = Duration::days(31);
    finish(&kit, client, ended - month).await;
    age(&kit, client, month).await;
    assert_eq!(tend(&kit).await.settled, 1);
    assert_eq!(free_user(&kit).status, UserStatus::Disabled);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn новый_сквад_и_лимит_доходят_до_всех_сами() {
    let Some(kit) = free_kit().await else { return };
    let client = guest_on_free(&kit, panel_time(Utc::now() - Duration::days(3))).await;
    spend(&kit, 6 * GIB);
    let period = row(&kit, client).await.period;
    let mut config = with("free_squad", squad(3).0.to_string().into());
    config["free_traffic_gb"] = 30.into();
    config["free_days"] = 7.into();
    configure(&kit, config).await;
    assert_eq!(tend(&kit).await.settled, 1);
    let user = free_user(&kit);
    assert_eq!(squads_of(&user), vec![squad(3).0]);
    assert_eq!(user.traffic_limit_bytes, i64::try_from(30 * GIB).unwrap());
    assert_eq!(
        user.user_traffic.used_traffic_bytes,
        i64::try_from(6 * GIB).unwrap()
    );
    assert_eq!(
        row(&kit, client).await.period,
        period,
        "новая длина — со следующего периода"
    );
    assert_eq!(tend(&kit).await, FreeRun::default());
    kit.db.cleanup().await;
}

#[tokio::test]
async fn без_сквада_вход_работает_а_доступа_нет() {
    let Some(kit) = free_kit().await else { return };
    let ended = panel_time(Utc::now() - Duration::hours(1));
    let client = guest_on_free(&kit, ended).await;
    let squads = kit.remna.squads();
    kit.remna.set_squads(
        squads
            .iter()
            .filter(|s| s.uuid != squad(2).0)
            .cloned()
            .collect(),
    );
    let mut user = free_user(&kit);
    user.active_internal_squads.clear();
    kit.remna.insert_user(user);
    let state = status(&kit, client).await;
    assert_eq!(state.subscription.status, "expired");
    let month = Duration::days(31);
    finish(&kit, client, ended - month).await;
    age(&kit, client, month).await;
    assert_eq!(tend(&kit).await, FreeRun::default());

    let second = enter(&kit, "b1b2c3d4e5f60718", "203.0.113.9").await;
    let second = second.login.principal.client_id;
    finish(&kit, second, Utc::now() - Duration::minutes(1)).await;
    assert_eq!(status(&kit, second).await.subscription.status, "expired");
    assert_eq!(free_users(&kit).len(), 1);

    kit.remna.set_squads(squads);
    assert_eq!(status(&kit, client).await.subscription.status, "free");
    assert_eq!(status(&kit, second).await.subscription.status, "free");
    assert_eq!(free_users(&kit).len(), 2);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn сбои_и_параллельные_запросы_дают_одного_пользователя() {
    let Some(kit) = free_kit().await else { return };
    let guest = enter(&kit, DEVICE, IP).await;
    let client = guest.login.principal.client_id;
    finish(&kit, client, Utc::now() - Duration::minutes(1)).await;
    let app = kit.services.app_api();
    kit.remna.fail_on("create_user", Fault::Unavailable);
    let refusal = refused(app.status(client, None).await);
    assert_eq!(
        (refusal.status, refusal.code.as_ref()),
        (503, "vpn_unavailable")
    );
    assert!(free_users(&kit).is_empty());
    kit.remna.fail_on("create_user", Fault::TimeoutAfterApply);
    assert_eq!(
        code(app.status(client, None).await),
        "vpn_unavailable",
        "ответ потерялся, пользователь создан"
    );
    assert_eq!(free_users(&kit).len(), 1);
    let before = kit.remna.calls_of("update_user").len();
    for state in join_all((0..8).map(|_| app.status(client, None))).await {
        assert_eq!(state.unwrap().subscription.status, "free");
    }
    assert_eq!(
        kit.remna.calls_of("update_user").len() - before,
        1,
        "переключает только первый запрос"
    );
    let user = free_user(&kit);
    assert_eq!(
        row(&kit, client).await.remna.unwrap().user_id,
        user.id,
        "свой пользователь найден по имени"
    );

    let month = Duration::days(31);
    finish(&kit, client, Utc::now() - month - Duration::hours(1)).await;
    age(&kit, client, month).await;
    kit.remna.fail_on("update_user", Fault::Unavailable);
    let run = tend(&kit).await;
    assert_eq!((run.settled, run.failed), (0, 1));
    assert_eq!(
        tend(&kit).await,
        FreeRun::default(),
        "повтор через несколько минут"
    );
    age(&kit, client, Duration::minutes(6)).await;
    assert_eq!(tend(&kit).await.settled, 1);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn занятое_имя_и_пропавший_пользователь_не_мешают() {
    let Some(kit) = free_kit().await else { return };
    let guest = enter(&kit, DEVICE, IP).await;
    let client = guest.login.principal.client_id;
    let base = {
        let template = kit.services.settings().username_template.clone();
        let mut conn = kit.services.store().conn().await.unwrap();
        name_base(&mut conn, client, &template).await.unwrap()
    };
    let mut stranger = sample_user(9_000, &remna_free_name(&base));
    stranger.description = Some("друг Пети".into());
    kit.remna.insert_user(stranger);
    let ended = panel_time(Utc::now() - Duration::hours(1));
    gift_over(&kit, client, ended).await;
    assert_eq!(status(&kit, client).await.subscription.status, "free");
    let user = free_user(&kit);
    assert_eq!(
        user.username,
        remna_free_spare_name(&base, guest.status.user_id)
    );
    use sn_remnawave::RemnawaveApi;
    kit.remna.delete_user(user.id).await.unwrap();
    let state = status(&kit, client).await;
    assert_eq!(state.subscription.status, "free");
    assert_eq!(
        state.subscription.free.unwrap().period_started_at,
        ended,
        "дата обновления прежняя"
    );
    let fresh = free_user(&kit);
    assert_ne!(fresh.id, user.id);
    assert_eq!(kit.remna.devices(fresh.id).len(), 1);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn гость_создаёт_кабинет_и_остаётся_на_том_же_доступе() {
    let Some(kit) = free_kit().await else { return };
    let letters = mailbox(&kit, serde_json::json!({ "login": "password" })).await;
    let guest = enter(&kit, DEVICE, IP).await;
    let me = principal(&kit, &guest.login.token).await;
    finish(
        &kit,
        me.client_id,
        panel_time(Utc::now() - Duration::hours(5)),
    )
    .await;
    let before = enter(&kit, DEVICE, IP).await.status;
    assert_eq!(before.subscription.status, "free");
    let app = kit.services.app_api();
    let who = meta(IP);
    app.register_account(&me, "alex@example.com", Some(PASSWORD), &who)
        .await
        .unwrap();
    let state = app
        .confirm_account(&me, &last_code(&letters), None, &who)
        .await
        .unwrap();
    assert_eq!(state.user_type, UserType::Account);
    assert_eq!(state.subscription.free, before.subscription.free);
    assert_eq!(state.vpn_profile.config, before.vpn_profile.config);
    assert_eq!(free_users(&kit).len(), 1);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn удалённый_клиент_не_оставляет_бесплатного_пользователя() {
    let Some(kit) = free_kit().await else { return };
    let client = guest_on_free(&kit, Utc::now() - Duration::hours(1)).await;
    let idle = enter(&kit, "b1b2c3d4e5f60718", "203.0.113.9").await;
    let idle = idle.login.principal.client_id;
    assert_eq!(count(&kit, "app_free_access").await, 2);
    let by = Actor::Admin(admin(&kit).await);
    kit.services.set_remna(Some(kit.remna.clone()));
    for id in [client, idle] {
        kit.services.clients().delete(id, by).await.unwrap();
    }
    assert!(kit.remna.users().is_empty(), "{:?}", kit.remna.users());
    kit.services
        .clients()
        .purge_deleted(100, std::time::Duration::from_secs(5))
        .await
        .unwrap();
    kit.services
        .clients()
        .drop_remna_leftovers(None, 100)
        .await
        .unwrap();
    assert_eq!(count(&kit, "app_free_access").await, 0);
    kit.db.cleanup().await;
}

async fn delete_own(kit: &Kit, client_id: ClientId) {
    let me = ClientPrincipal {
        client_id,
        channel: sn_domain::access::ClientChannel::Cabinet,
        full_access: true,
        session_id: None,
    };
    let tapped = DeletionRequest {
        confirm: true,
        ..DeletionRequest::default()
    };
    let done = kit
        .services
        .app_api()
        .delete_account(&me, &tapped, &meta(IP))
        .await
        .unwrap();
    assert_eq!(done, Deletion::Deleted);
}

#[tokio::test]
async fn после_удаления_аккаунта_остаток_бесплатного_трафика_прежний() {
    let Some(kit) = free_kit().await else { return };
    let ended = panel_time(Utc::now() - Duration::hours(2));
    let client = guest_on_free(&kit, ended).await;
    spend(&kit, 3 * GIB);
    delete_own(&kit, client).await;
    assert!(kit.remna.users().is_empty(), "{:?}", kit.remna.users());
    assert_eq!(count(&kit, "app_free_access").await, 0);

    let again = enter(&kit, DEVICE, IP).await;
    assert!(again.created);
    let client = again.login.principal.client_id;
    let shown = &again.status.subscription;
    assert_eq!(shown.status, "free");
    assert_eq!(shown.trial_denied_reason.as_deref(), Some(DENIED_DEVICE));
    let free = shown.free.clone().unwrap();
    assert_eq!(
        (
            free.traffic_limit_bytes,
            free.traffic_used_bytes,
            free.traffic_left_bytes
        ),
        (LIMIT, 3 * GIB, LIMIT - 3 * GIB)
    );
    assert_eq!(free.period_started_at, ended);
    assert_eq!(free.refresh_at, ended + Duration::days(30));
    let user = free_user(&kit);
    assert_eq!(
        user.traffic_limit_bytes,
        i64::try_from(LIMIT - 3 * GIB).unwrap()
    );
    let updates = kit.remna.calls_of("update_user").len();
    status(&kit, client).await;
    assert_eq!(kit.remna.calls_of("update_user").len(), updates);

    spend(&kit, 2 * GIB);
    age_measure(&kit, client).await;
    let free = status(&kit, client).await.subscription.free.unwrap();
    assert_eq!(free.traffic_used_bytes, 5 * GIB);
    let card = kit.services.clients().card(client).await.unwrap();
    assert_eq!(card.free.unwrap().traffic_used_bytes, 5 * GIB);

    delete_own(&kit, client).await;
    let third = enter(&kit, DEVICE, IP).await;
    let client = third.login.principal.client_id;
    let free = third.status.subscription.free.clone().unwrap();
    assert_eq!(free.traffic_used_bytes, 5 * GIB, "расход складывается");
    let mut user = free_user(&kit);
    user.user_traffic.used_traffic_bytes = user.traffic_limit_bytes;
    user.status = UserStatus::Limited;
    kit.remna.insert_user(user);
    let state = status(&kit, client).await;
    assert_eq!(state.vpn_profile.status, "limited");
    assert_eq!(state.subscription.free.unwrap().traffic_left_bytes, 0);

    age(&kit, client, Duration::days(30)).await;
    let free = status(&kit, client).await.subscription.free.unwrap();
    assert_eq!(
        (free.traffic_limit_bytes, free.traffic_used_bytes),
        (LIMIT, 0),
        "новый период начинается заново"
    );
    let user = free_user(&kit);
    assert_eq!(user.traffic_limit_bytes, i64::try_from(LIMIT).unwrap());
    assert_eq!(row(&kit, client).await.spent_bytes, 0);
    kit.db.cleanup().await;
}

#[tokio::test]
async fn чужой_телефон_с_тем_же_отпечатком_не_теряет_бесплатный_трафик() {
    let Some(kit) = free_kit().await else { return };
    let app = kit.services.app_api();
    let phone = |device: &str| GuestRequest {
        fingerprint: Some("одинаковая-модель".into()),
        ..request(device)
    };
    let first = app.guest_login(&phone(DEVICE), &meta(IP)).await.unwrap();
    let client = first.login.principal.client_id;
    gift_over(&kit, client, Utc::now() - Duration::hours(1)).await;
    status(&kit, client).await;
    spend(&kit, LIMIT);
    delete_own(&kit, client).await;
    let other = app
        .guest_login(&phone("b1b2c3d4e5f60718"), &meta(IP))
        .await
        .unwrap();
    let shown = &other.status.subscription;
    assert_eq!(shown.trial_denied_reason.as_deref(), Some(DENIED_DEVICE));
    let free = shown.free.clone().unwrap();
    assert_eq!(
        (free.traffic_limit_bytes, free.traffic_used_bytes),
        (LIMIT, 0)
    );
    kit.db.cleanup().await;
}

#[tokio::test]
async fn без_бесплатного_доступа_ничего_не_меняется() {
    let Some(kit) = app_kit().await else { return };
    let guest = enter(&kit, DEVICE, IP).await;
    let client = guest.login.principal.client_id;
    finish(&kit, client, Utc::now() - Duration::hours(1)).await;
    let state = status(&kit, client).await;
    assert_eq!(state.subscription.status, "expired");
    let shown = serde_json::to_value(&state.subscription).unwrap();
    assert!(shown.get("free").is_none(), "{shown}");
    assert_eq!(count(&kit, "app_free_access").await, 0);
    assert_eq!(kit.remna.users().len(), 1);
    assert_eq!(tend(&kit).await, FreeRun::default());
    kit.db.cleanup().await;
}

#[tokio::test]
async fn карточка_клиента_показывает_остаток_бесплатного_доступа() {
    let Some(kit) = free_kit().await else { return };
    let guest = enter(&kit, DEVICE, IP).await;
    let client = guest.login.principal.client_id;
    let clients = kit.services.clients();
    assert!(clients.card(client).await.unwrap().free.is_none());
    gift_over(&kit, client, Utc::now() - Duration::hours(3)).await;
    status(&kit, client).await;
    spend(&kit, 3 * GIB);
    age_measure(&kit, client).await;
    let state = status(&kit, client).await.subscription.free.unwrap();
    let shown = clients.card(client).await.unwrap().free.unwrap();
    assert_eq!(
        (shown.traffic_used_bytes, shown.traffic_limit_bytes),
        (3 * GIB, LIMIT)
    );
    assert_eq!(shown.refresh_at, state.refresh_at);
    spend(&kit, LIMIT);
    let used = || async {
        let card = clients.card(client).await.unwrap();
        card.free.unwrap().traffic_used_bytes
    };
    kit.remna.fail_on("get_user", Fault::Timeout);
    kit.services.app_api().measure_free(client).await;
    assert_eq!(used().await, 3 * GIB, "без ответа остаётся прежнее");
    kit.services.app_api().measure_free(client).await;
    assert_eq!(used().await, LIMIT, "приложение ещё не спрашивало");
    configure(&kit, with("free", false.into())).await;
    tend(&kit).await;
    assert!(clients.card(client).await.unwrap().free.is_none());
    kit.db.cleanup().await;
}

async fn age_measure(kit: &Kit, client: ClientId) {
    let mut conn = kit.services.store().conn().await.unwrap();
    sqlx::query(
        "UPDATE app_free_access SET synced_at = synced_at - interval '11 minutes' WHERE client_id = $1",
    )
    .bind(client.0)
    .execute(conn.conn())
    .await
    .unwrap();
}

#[tokio::test]
async fn кабинет_без_выданного_доступа_остаётся_пустым() {
    let Some(kit) = free_kit().await else { return };
    let newcomer = {
        let mut conn = kit.services.store().conn().await.unwrap();
        let created = conn
            .clients()
            .create(&NewClient {
                locale: Locale::Ru,
                registration_source: RegistrationSource::Web,
                note: None,
            })
            .await
            .unwrap();
        conn.app_free().enter(created.id, Utc::now()).await.unwrap();
        created
    };
    let empty = |kit: &Kit| {
        let services = kit.services.clone();
        let newcomer = newcomer.clone();
        async move {
            let mut conn = services.store().conn().await.unwrap();
            crate::telegram_link::is_empty(&mut conn, &newcomer, IdentityKind::Email)
                .await
                .unwrap()
        }
    };
    assert!(empty(&kit).await);
    assert_eq!(status(&kit, newcomer.id).await.subscription.status, "free");
    assert!(!empty(&kit).await, "у клиента уже есть доступ");
    kit.db.cleanup().await;
}
