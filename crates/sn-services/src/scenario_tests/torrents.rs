use crate::Services;
use crate::alerts::{AlertsUpdate, RouteInput};
use crate::checkout::testkit::{Kit, client, kit_clocked};
use crate::{Clock, FixedClock};
use chrono::{DateTime, Duration, TimeZone, Utc};
use sn_domain::alerts::AlertKind;
use sn_domain::ids::{ClientId, RemnaUserId, SubscriptionId};
use sn_domain::module::ModuleId;
use sn_domain::subscription::Subscription;
use sn_modules::catalog::torrents::{
    self, LIFT_TASK, LastPoll, MEASURES_KEY, Measures, MeasuresInput, POLL_KEY, POLL_TASK,
    RestrictInput, TorrentsModule, WarnInput,
};
use sn_modules::{CoreApi, Module, NodesReply, PluginTrouble};
use sn_remnawave::UserStatus;
use sn_remnawave::fake::Fault;
use sn_remnawave::models::{
    NodePlugin, NodePluginConfig, PluginNode, TorrentActionReport, TorrentBlockerPlugin,
    TorrentNodeRef, TorrentReport, TorrentReportDetails, TorrentUserRef,
};
use sn_store::Db;
use std::sync::Arc;
use uuid::Uuid;

const SECRET: &str = "0123456789abcdef0123456789abcdef";

fn at(day: u32, hour: u32, minute: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, day, hour, minute, 0)
        .unwrap()
}

struct Env {
    kit: Kit,
    clock: Arc<FixedClock>,
}

impl Env {
    fn services(&self) -> &Services {
        &self.kit.services
    }

    async fn switch(&self, on: bool) {
        self.services()
            .modules()
            .set_enabled(self.services().store(), ModuleId::Torrents, on, None)
            .await
            .unwrap();
    }

    async fn measures(&self, warn: Option<u32>, restrict: Option<u32>) {
        let input = MeasuresInput {
            warn: WarnInput {
                on: warn.is_some(),
                reports: warn.unwrap_or(3),
                days: 7,
            },
            restrict: RestrictInput {
                on: restrict.is_some(),
                reports: restrict.unwrap_or(10),
                days: 7,
                hours: 24,
            },
        };
        let mut conn = self.services().store().conn().await.unwrap();
        let next = Measures::load(&mut conn)
            .await
            .unwrap()
            .changed(&input, 14, self.clock.now())
            .unwrap();
        conn.settings()
            .set_as(MEASURES_KEY, &next, None)
            .await
            .unwrap();
    }

    async fn poll(&self) -> torrents::PollReport {
        torrents::poll(&self.services().module_context(), self.clock.now())
            .await
            .unwrap()
    }

    async fn rows(&self) -> i64 {
        self.number("SELECT count(*) FROM torrent_reports").await
    }

    async fn number(&self, sql: &str) -> i64 {
        let mut conn = self.services().store().conn().await.unwrap();
        sqlx::query_scalar(sql)
            .fetch_one(conn.conn())
            .await
            .unwrap()
    }

    async fn finish(self) {
        self.kit.db.cleanup().await;
    }
}

async fn env(enabled: bool) -> Option<Env> {
    let clock = Arc::new(FixedClock::new(at(10, 12, 0)));
    let kit = kit_clocked(vec![Arc::new(TorrentsModule)], clock.clone()).await?;
    let env = Env { kit, clock };
    env.switch(enabled).await;
    Some(env)
}

async fn trial(env: &Env, telegram_id: i64) -> (ClientId, Subscription, RemnaUserId) {
    let services = env.services();
    let client_id = client(services, telegram_id).await;
    let order = services
        .checkout()
        .start_trial(client_id, None)
        .await
        .unwrap();
    services.fulfillment().run(order).await.unwrap();
    let mut conn = services.store().conn().await.unwrap();
    let subscription = conn
        .subscriptions()
        .by_client(client_id)
        .await
        .unwrap()
        .into_iter()
        .find(|s| s.ended_at.is_none())
        .unwrap();
    let user = subscription.remna.as_ref().unwrap().user_id;
    (client_id, subscription, user)
}

fn report(id: i64, user: RemnaUserId, happened: DateTime<Utc>) -> TorrentReport {
    TorrentReport {
        id,
        user_id: user,
        user: TorrentUserRef::default(),
        node: TorrentNodeRef {
            uuid: Uuid::from_u128(2),
            name: "NL-2".into(),
            country_code: "NL".into(),
        },
        report: TorrentReportDetails {
            action_report: TorrentActionReport {
                blocked: true,
                ip: "203.0.113.7".into(),
                block_duration: 3600,
                will_unblock_at: Some(happened + Duration::hours(1)),
                processed_at: Some(happened),
            },
        },
        created_at: happened + Duration::seconds(5),
    }
}

fn reports(
    first: i64,
    count: i64,
    user: RemnaUserId,
    started: DateTime<Utc>,
) -> Vec<TorrentReport> {
    (0..count)
        .map(|n| report(first + n, user, started + Duration::minutes(n)))
        .collect()
}

fn webhook(user: RemnaUserId, happened: DateTime<Utc>) -> Vec<u8> {
    serde_json::to_vec(&serde_json::json!({
        "scope": "torrent_blocker",
        "event": "torrent_blocker.report",
        "timestamp": happened,
        "data": {
            "node": {
                "uuid": Uuid::from_u128(2), "name": "NL-2", "address": "198.51.100.22",
                "isConnected": true, "isDisabled": false
            },
            "user": sn_remnawave::fake::sample_user(user.0, "sn_test"),
            "report": {
                "actionReport": {
                    "blocked": true, "ip": "203.0.113.7", "blockDuration": 3600,
                    "willUnblockAt": happened + Duration::hours(1),
                    "userId": user.0.to_string(), "processedAt": happened
                },
                "xrayReport": { "destination": "tracker.example.org:6969", "network": "tcp", "ts": 1 }
            }
        }
    }))
    .unwrap()
}

async fn deliver(env: &Env, user: RemnaUserId, happened: DateTime<Utc>) {
    let services = env.services();
    services.set_remna_webhook_secret(Some(SECRET.into()));
    let body = webhook(user, happened);
    services
        .remna_sync()
        .accept_webhook(Some(&sn_remnawave::webhook::sign(SECRET, &body)), &body)
        .await
        .unwrap();
}

async fn notices(env: &Env, client_id: ClientId) -> Vec<(String, serde_json::Value)> {
    let mut conn = env.services().store().conn().await.unwrap();
    sqlx::query_as(
        "SELECT payload ->> 'template', payload -> 'params' FROM jobs \
         WHERE kind = 'notify' AND (payload ->> 'client_id')::bigint = $1 \
           AND payload ->> 'template' LIKE 'torrent%' ORDER BY id",
    )
    .bind(client_id.0)
    .fetch_all(conn.conn())
    .await
    .unwrap()
}

#[derive(Debug, sqlx::FromRow)]
struct MeasureRow {
    tries: i32,
    done_at: Option<DateTime<Utc>>,
    lift_due_at: Option<DateTime<Utc>>,
    lifted_at: Option<DateTime<Utc>>,
    lift_reason: Option<String>,
}

async fn restrictions(env: &Env, subscription: SubscriptionId) -> Vec<MeasureRow> {
    let mut conn = env.services().store().conn().await.unwrap();
    sqlx::query_as(
        "SELECT tries, done_at, lift_due_at, lifted_at, lift_reason FROM torrent_measures \
         WHERE subscription_id = $1 AND kind = 'restrict' ORDER BY id",
    )
    .bind(subscription.0)
    .fetch_all(conn.conn())
    .await
    .unwrap()
}

fn status(env: &Env, user: RemnaUserId) -> UserStatus {
    env.kit.remna.user(user).unwrap().status
}

fn plugin_calls(env: &Env) -> Vec<String> {
    env.kit
        .remna
        .calls()
        .into_iter()
        .filter(|call| {
            [
                "torrent_blocker_reports",
                "torrent_blocker_stats",
                "node_plugins",
                "node_plugin",
                "plugin_nodes",
                "execute_node_plugin",
            ]
            .contains(&call.as_str())
        })
        .collect()
}

#[tokio::test]
async fn выключенный_модуль_ничего_не_спрашивает_и_не_хранит() {
    let Some(env) = env(false).await else { return };
    let (_, _, user) = trial(&env, 8_001).await;
    env.kit
        .remna
        .set_torrent_reports(reports(1, 5, user, at(10, 10, 0)));
    deliver(&env, user, at(10, 11, 0)).await;
    assert_eq!(env.rows().await, 0);
    assert!(
        !env.services()
            .alerts()
            .kinds()
            .contains(&AlertKind::Torrents)
    );
    assert!(env.services().alerts().collect().await.unwrap().is_empty());
    assert_eq!(
        env.number("SELECT count(*) FROM bot_state WHERE key LIKE '%torrents%'")
            .await,
        0
    );
    let ctx = env.services().module_context();
    for task in TorrentsModule.cleanup_tasks() {
        TorrentsModule.run_task(&ctx, task.name).await.unwrap();
    }
    assert_eq!(plugin_calls(&env), Vec::<String>::new());
    let scheduled: Vec<&str> = TorrentsModule.tasks().iter().map(|t| t.name).collect();
    assert_eq!(scheduled, [POLL_TASK]);
    assert!(!ModuleId::Torrents.info().enabled_by_default);
    env.finish().await;
}

#[tokio::test]
async fn отчёт_из_вебхука_и_из_опроса_считается_один_раз() {
    let Some(env) = env(true).await else { return };
    let (client_id, _, user) = trial(&env, 8_002).await;
    deliver(&env, user, at(10, 11, 0)).await;
    deliver(&env, user, at(10, 11, 0)).await;
    assert_eq!(env.rows().await, 1);
    let mut known = vec![report(41, user, at(10, 11, 0))];
    known.push(report(42, user, at(10, 11, 30)));
    known.push(report(43, RemnaUserId(987_654), at(10, 11, 40)));
    env.kit.remna.set_torrent_reports(known.clone());
    let first = env.poll().await;
    assert!(first.supported);
    assert_eq!(first.added, 1);
    assert_eq!(env.poll().await.added, 0);
    assert_eq!(env.rows().await, 2);
    deliver(&env, user, at(10, 11, 30)).await;
    assert_eq!(env.rows().await, 2);
    let mut conn = env.services().store().conn().await.unwrap();
    let totals = torrents::store::totals(&mut conn, at(9, 0, 0), 10, 0)
        .await
        .unwrap();
    assert_eq!(totals.len(), 1);
    assert_eq!(totals[0].client_id, client_id.0);
    assert_eq!(totals[0].reports, 2);
    let stored: Vec<String> = sqlx::query_scalar("SELECT payload::text FROM remna_events")
        .fetch_all(conn.conn())
        .await
        .unwrap();
    assert!(!stored.is_empty());
    assert!(stored.iter().all(|p| !p.contains("203.0.113.7")));
    drop(conn);
    env.kit
        .remna
        .set_torrent_reports(vec![report(1, user, at(10, 11, 50))]);
    assert_eq!(env.poll().await.added, 1, "журнал Remnawave очистили");
    assert_eq!(env.rows().await, 3);
    env.finish().await;
}

#[tokio::test]
async fn опрос_читает_историю_за_срок_хранения_и_убирает_старое() {
    let Some(env) = env(true).await else { return };
    let (_, _, user) = trial(&env, 8_003).await;
    let mut all = reports(1, 700, user, at(1, 0, 0) - Duration::days(30));
    all.extend(reports(701, 900, user, at(2, 0, 0)));
    env.kit.remna.set_torrent_reports(all);
    assert_eq!(env.poll().await.added, 900);
    assert_eq!(env.rows().await, 900);
    assert_eq!(env.kit.remna.calls_of("torrent_blocker_reports").len(), 2);
    env.poll().await;
    assert_eq!(
        env.kit.remna.calls_of("torrent_blocker_reports").len(),
        3,
        "без новых отчётов хватает одной страницы"
    );
    let ctx = env.services().module_context();
    assert_eq!(torrents::prune(&ctx, at(16, 7, 30)).await.unwrap(), 450);
    assert_eq!(env.rows().await, 450);
    env.finish().await;
}

#[tokio::test]
async fn без_плагинов_в_remnawave_модуль_ничего_не_ломает() {
    let Some(env) = env(true).await else { return };
    let (client_id, _, user) = trial(&env, 8_004).await;
    env.kit.remna.without_plugins();
    env.measures(Some(1), Some(1)).await;
    let polled = env.poll().await;
    assert!(!polled.supported);
    assert_eq!(polled.added, 0);
    let last: LastPoll = {
        let mut conn = env.services().store().conn().await.unwrap();
        let value = conn.bot_state().get(POLL_KEY).await.unwrap().unwrap();
        serde_json::from_value(value).unwrap()
    };
    assert!(last.ok);
    assert!(!last.supported);
    let services = env.services();
    assert_eq!(CoreApi::plugin_nodes(services).await.unwrap(), None);
    assert_eq!(
        services
            .unblock_addresses(vec!["203.0.113.7".into()])
            .await
            .unwrap(),
        NodesReply::Unsupported
    );
    assert!(notices(&env, client_id).await.is_empty());
    assert_eq!(status(&env, user), UserStatus::Active);
    TorrentsModule
        .run_task(&services.module_context(), POLL_TASK)
        .await
        .unwrap();
    env.finish().await;
}

#[tokio::test]
async fn недоступная_remnawave_не_роняет_опрос() {
    let Some(env) = env(true).await else { return };
    let (_, _, user) = trial(&env, 8_005).await;
    env.kit
        .remna
        .set_torrent_reports(reports(1, 2, user, at(10, 11, 0)));
    env.kit
        .remna
        .fail_on("torrent_blocker_reports", Fault::Unavailable);
    assert_eq!(env.poll().await.added, 0);
    let last: LastPoll = {
        let mut conn = env.services().store().conn().await.unwrap();
        let value = conn.bot_state().get(POLL_KEY).await.unwrap().unwrap();
        serde_json::from_value(value).unwrap()
    };
    assert!(!last.ok);
    assert_eq!(env.poll().await.added, 2);
    env.kit.remna.set_plugin_nodes_offline(true);
    assert_eq!(
        env.services()
            .unblock_addresses(vec!["203.0.113.7".into()])
            .await
            .unwrap(),
        NodesReply::NoNodes
    );
    env.finish().await;
}

#[tokio::test]
async fn меры_не_срабатывают_пока_их_не_включили() {
    let Some(env) = env(true).await else { return };
    let (client_id, subscription, user) = trial(&env, 8_006).await;
    env.kit
        .remna
        .set_torrent_reports(reports(1, 60, user, at(10, 10, 0)));
    assert_eq!(env.poll().await.added, 60);
    assert_eq!(status(&env, user), UserStatus::Active);
    assert!(notices(&env, client_id).await.is_empty());
    assert!(restrictions(&env, subscription.id).await.is_empty());
    env.measures(Some(3), Some(10)).await;
    env.clock.set(at(10, 12, 5));
    env.poll().await;
    assert_eq!(
        status(&env, user),
        UserStatus::Active,
        "отчёты до включения меры не считаются"
    );
    assert!(notices(&env, client_id).await.is_empty());
    assert_eq!(env.number("SELECT count(*) FROM torrent_measures").await, 0);
    env.finish().await;
}

#[tokio::test]
async fn предупреждение_приходит_один_раз_за_срок() {
    let Some(env) = env(true).await else { return };
    let (client_id, _, user) = trial(&env, 8_007).await;
    env.measures(Some(3), None).await;
    let mut known = reports(1, 2, user, at(10, 12, 1));
    env.kit.remna.set_torrent_reports(known.clone());
    env.clock.set(at(10, 12, 10));
    env.poll().await;
    assert!(notices(&env, client_id).await.is_empty());
    known.extend(reports(3, 1, user, at(10, 12, 12)));
    env.kit.remna.set_torrent_reports(known.clone());
    env.clock.set(at(10, 12, 15));
    env.poll().await;
    let sent = notices(&env, client_id).await;
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].0, torrents::TEMPLATE_WARNING);
    assert_eq!(sent[0].1["also_mail"], true);
    assert_eq!(status(&env, user), UserStatus::Active);
    known.extend(reports(10, 20, user, at(11, 12, 0)));
    env.kit.remna.set_torrent_reports(known.clone());
    env.clock.set(at(11, 13, 0));
    env.poll().await;
    assert_eq!(
        notices(&env, client_id).await.len(),
        1,
        "повтор не раньше чем через неделю"
    );
    known.extend(reports(40, 3, user, at(18, 12, 0)));
    env.kit.remna.set_torrent_reports(known);
    env.clock.set(at(18, 13, 0));
    env.poll().await;
    assert_eq!(notices(&env, client_id).await.len(), 2);
    env.finish().await;
}

#[tokio::test]
async fn подписка_выключается_на_срок_и_включается_сама() {
    let Some(env) = env(true).await else { return };
    let (client_id, subscription, user) = trial(&env, 8_008).await;
    let (_, _, quiet) = trial(&env, 8_009).await;
    env.measures(Some(3), Some(10)).await;
    let mut known = reports(1, 10, user, at(10, 12, 1));
    known.extend(reports(50, 9, quiet, at(10, 12, 1)));
    env.kit.remna.set_torrent_reports(known);
    env.clock.set(at(10, 12, 30));
    env.poll().await;
    assert_eq!(status(&env, user), UserStatus::Disabled);
    assert_eq!(status(&env, quiet), UserStatus::Active);
    assert_eq!(env.kit.remna.calls_of("drop_connections").len(), 1);
    let sent = notices(&env, client_id).await;
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0].0, torrents::TEMPLATE_RESTRICTED);
    assert_eq!(sent[0].1["until"], "11.12 в 12:30");
    let rows = restrictions(&env, subscription.id).await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].lift_due_at, Some(at(11, 12, 30)));
    env.poll().await;
    assert_eq!(restrictions(&env, subscription.id).await.len(), 1);
    let listed = async || {
        let mut conn = env.services().store().conn().await.unwrap();
        torrents::store::totals(&mut conn, at(11, 0, 0), 10, 0)
            .await
            .unwrap()
    };
    let paused = listed().await;
    assert_eq!(
        paused.len(),
        1,
        "пауза видна и без отчётов за выбранный срок"
    );
    assert_eq!(
        (paused[0].client_id, paused[0].reports, paused[0].last_at),
        (client_id.0, 0, None)
    );
    let ctx = env.services().module_context();
    env.clock.set(at(11, 12, 29));
    TorrentsModule.run_task(&ctx, LIFT_TASK).await.unwrap();
    assert_eq!(status(&env, user), UserStatus::Disabled);
    env.clock.set(at(11, 12, 31));
    TorrentsModule.run_task(&ctx, LIFT_TASK).await.unwrap();
    assert_eq!(status(&env, user), UserStatus::Active);
    let rows = restrictions(&env, subscription.id).await;
    assert_eq!(rows[0].lift_reason.as_deref(), Some("time"));
    assert!(listed().await.is_empty());
    assert_eq!(
        notices(&env, client_id).await.last().unwrap().0,
        torrents::TEMPLATE_LIFTED
    );
    env.poll().await;
    assert_eq!(
        status(&env, user),
        UserStatus::Active,
        "старые отчёты второй раз не наказывают"
    );
    let journal: Vec<(String, String)> = {
        let mut conn = env.services().store().conn().await.unwrap();
        sqlx::query_as(
            "SELECT action, details::text FROM audit_log WHERE action LIKE 'subscription.torrents%' ORDER BY id",
        )
        .fetch_all(conn.conn())
        .await
        .unwrap()
    };
    assert_eq!(
        journal.iter().map(|(a, _)| a.as_str()).collect::<Vec<_>>(),
        ["subscription.torrents_off", "subscription.torrents_on"]
    );
    assert!(journal.iter().all(|(_, d)| !d.contains("203.0.113")));
    env.finish().await;
}

#[tokio::test]
async fn сбой_remnawave_не_теряет_и_не_дублирует_меру() {
    let Some(env) = env(true).await else { return };
    let (client_id, subscription, user) = trial(&env, 8_010).await;
    env.measures(None, Some(5)).await;
    env.kit
        .remna
        .set_torrent_reports(reports(1, 5, user, at(10, 12, 1)));
    env.clock.set(at(10, 12, 30));
    env.kit.remna.fail_on("disable_user", Fault::Unavailable);
    env.poll().await;
    let rows = restrictions(&env, subscription.id).await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].tries, 1);
    assert_eq!(rows[0].done_at, None);
    assert_eq!(status(&env, user), UserStatus::Active);
    assert!(notices(&env, client_id).await.is_empty());
    env.clock.set(at(10, 12, 35));
    env.poll().await;
    assert_eq!(status(&env, user), UserStatus::Disabled);
    let rows = restrictions(&env, subscription.id).await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].lift_due_at, Some(at(11, 12, 35)));
    assert_eq!(notices(&env, client_id).await.len(), 1);
    let ctx = env.services().module_context();
    env.clock.set(at(11, 13, 0));
    env.kit.remna.fail_on("enable_user", Fault::Unavailable);
    torrents::lift_due(&ctx, at(11, 13, 0), false)
        .await
        .unwrap();
    assert_eq!(restrictions(&env, subscription.id).await[0].lifted_at, None);
    torrents::lift_due(&ctx, at(11, 13, 2), false)
        .await
        .unwrap();
    assert_eq!(status(&env, user), UserStatus::Active);
    assert!(
        restrictions(&env, subscription.id).await[0]
            .lifted_at
            .is_some()
    );
    assert_eq!(notices(&env, client_id).await.len(), 2);
    env.finish().await;
}

#[tokio::test]
async fn потерянный_ответ_remnawave_не_оставляет_подписку_выключенной() {
    let Some(env) = env(true).await else { return };
    let (_, subscription, user) = trial(&env, 8_011).await;
    env.measures(None, Some(5)).await;
    env.kit
        .remna
        .set_torrent_reports(reports(1, 5, user, at(10, 12, 1)));
    env.clock.set(at(10, 12, 30));
    env.kit
        .remna
        .fail_on("disable_user", Fault::TimeoutAfterApply);
    env.kit.remna.fail_on("get_user", Fault::Unavailable);
    env.poll().await;
    env.clock.set(at(10, 12, 35));
    env.poll().await;
    let rows = restrictions(&env, subscription.id).await;
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert!(rows[0].done_at.is_some(), "{rows:?}");
    assert_eq!(status(&env, user), UserStatus::Disabled);
    env.clock.set(at(11, 12, 40));
    TorrentsModule
        .run_task(&env.services().module_context(), LIFT_TASK)
        .await
        .unwrap();
    assert_eq!(status(&env, user), UserStatus::Active);
    env.finish().await;
}

#[tokio::test]
async fn чужое_выключение_модуль_не_трогает() {
    let Some(env) = env(true).await else { return };
    let (client_id, subscription, user) = trial(&env, 8_012).await;
    env.measures(None, Some(5)).await;
    let mut off = env.kit.remna.user(user).unwrap();
    off.status = UserStatus::Disabled;
    env.kit.remna.insert_user(off);
    env.kit
        .remna
        .set_torrent_reports(reports(1, 5, user, at(10, 12, 1)));
    env.clock.set(at(10, 12, 30));
    env.poll().await;
    let rows = restrictions(&env, subscription.id).await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].lift_reason.as_deref(), Some("skipped"));
    assert!(notices(&env, client_id).await.is_empty());
    env.clock.set(at(12, 12, 0));
    TorrentsModule
        .run_task(&env.services().module_context(), LIFT_TASK)
        .await
        .unwrap();
    assert_eq!(
        status(&env, user),
        UserStatus::Disabled,
        "выключенную не модулем подписку он не включает"
    );
    env.finish().await;
}

#[tokio::test]
async fn выключенный_модуль_возвращает_подписки() {
    let Some(env) = env(true).await else { return };
    let (client_id, subscription, user) = trial(&env, 8_013).await;
    env.measures(None, Some(5)).await;
    env.kit
        .remna
        .set_torrent_reports(reports(1, 5, user, at(10, 12, 1)));
    env.clock.set(at(10, 12, 30));
    env.poll().await;
    assert_eq!(status(&env, user), UserStatus::Disabled);
    env.switch(false).await;
    TorrentsModule
        .run_task(&env.services().module_context(), LIFT_TASK)
        .await
        .unwrap();
    assert_eq!(status(&env, user), UserStatus::Active);
    let rows = restrictions(&env, subscription.id).await;
    assert_eq!(rows[0].lift_reason.as_deref(), Some("off"));
    assert_eq!(
        notices(&env, client_id).await.len(),
        1,
        "клиенту про выключенный модуль не пишут"
    );
    env.finish().await;
}

#[tokio::test]
async fn клиента_из_списка_не_трогать_меры_обходят() {
    let Some(env) = env(true).await else { return };
    let (kept, _, kept_user) = trial(&env, 8_014).await;
    let (_, _, other_user) = trial(&env, 8_015).await;
    let mut config = sn_modules::ModuleConfig::default();
    config
        .0
        .insert("skip".into(), serde_json::json!(format!("№{}", kept.0)));
    env.services()
        .modules()
        .set_config(env.services().store(), ModuleId::Torrents, config, None)
        .await
        .unwrap();
    env.measures(Some(3), Some(5)).await;
    let mut known = reports(1, 9, kept_user, at(10, 12, 1));
    known.extend(reports(20, 9, other_user, at(10, 12, 1)));
    env.kit.remna.set_torrent_reports(known);
    env.clock.set(at(10, 12, 30));
    env.poll().await;
    assert_eq!(status(&env, kept_user), UserStatus::Active);
    assert_eq!(status(&env, other_user), UserStatus::Disabled);
    assert!(notices(&env, kept).await.is_empty());
    assert_eq!(env.rows().await, 18, "в списке отчёты видны у всех");
    env.finish().await;
}

#[tokio::test]
async fn пауза_панели_останавливает_меры() {
    let Some(env) = env(true).await else { return };
    let (_, _, user) = trial(&env, 8_016).await;
    env.measures(None, Some(5)).await;
    env.kit
        .remna
        .set_torrent_reports(reports(1, 5, user, at(10, 12, 1)));
    env.clock.set(at(10, 12, 30));
    let paused = env
        .services()
        .pause_gate()
        .pause(std::time::Duration::from_millis(10))
        .await;
    env.poll().await;
    assert_eq!(status(&env, user), UserStatus::Active);
    assert_eq!(env.rows().await, 5);
    drop(paused);
    env.poll().await;
    assert_eq!(status(&env, user), UserStatus::Disabled);
    env.finish().await;
}

#[tokio::test]
async fn администраторам_пишут_без_адреса_и_не_чаще_раза_в_сутки() {
    let Some(env) = env(true).await else { return };
    let (_, _, user) = trial(&env, 8_017).await;
    let services = env.services();
    let mut known = reports(1, 3, user, at(8, 12, 0));
    env.kit.remna.set_torrent_reports(known.clone());
    env.poll().await;
    assert!(
        services.alerts().collect().await.unwrap().is_empty(),
        "вид уведомлений выключен"
    );
    let admin = crate::scenario_tests::owner(services).await;
    services
        .alerts()
        .update(
            &AlertsUpdate {
                routes: vec![RouteInput {
                    kind: AlertKind::Torrents,
                    on: true,
                    topic: None,
                }],
            },
            admin,
        )
        .await
        .unwrap();
    known.extend(reports(10, 4, user, at(10, 12, 1)));
    env.kit.remna.set_torrent_reports(known.clone());
    env.clock.set(at(10, 12, 10));
    env.poll().await;
    let got = services.alerts().collect().await.unwrap();
    assert_eq!(got.len(), 1, "{got:?}");
    assert_eq!(got[0].kind, AlertKind::Torrents);
    assert!(
        got[0].html.contains("Торренты у клиента"),
        "{}",
        got[0].html
    );
    assert!(got[0].html.contains("Отчётов за 7 дней: 7"));
    assert!(got[0].html.contains("Нода: NL-2"));
    assert!(!got[0].html.contains("203.0.113"));
    assert_eq!(got[0].path, "/admin/clients/torrents");
    known.extend(reports(20, 2, user, at(10, 13, 0)));
    env.kit.remna.set_torrent_reports(known.clone());
    env.clock.set(at(10, 13, 30));
    env.poll().await;
    assert!(services.alerts().collect().await.unwrap().is_empty());
    known.extend(reports(30, 1, user, at(12, 13, 0)));
    env.kit.remna.set_torrent_reports(known);
    env.clock.set(at(12, 13, 30));
    env.poll().await;
    assert_eq!(services.alerts().collect().await.unwrap().len(), 1);
    env.finish().await;
}

#[tokio::test]
async fn состояние_плагина_по_нодам_без_настроек() {
    let Some(env) = env(true).await else { return };
    let node = |n: u128, name: &str, plugin: Option<u128>| PluginNode {
        uuid: Uuid::from_u128(n),
        name: name.into(),
        address: String::new(),
        ips: Vec::new(),
        is_connected: true,
        is_disabled: false,
        last_status_change: None,
        xray_uptime: 0.0,
        view_position: i64::try_from(n).unwrap(),
        active_plugin_uuid: plugin.map(Uuid::from_u128),
        versions: None,
        system: None,
        config_profile: None,
    };
    let plugin = |n: u128, name: &str, enabled: bool| NodePlugin {
        uuid: Uuid::from_u128(n),
        name: name.into(),
        plugin_config: Some(NodePluginConfig {
            torrent_blocker: TorrentBlockerPlugin { enabled },
        }),
    };
    env.kit.remna.set_node_plugins(
        vec![plugin(77, "Default", true), plugin(78, "Запасной", false)],
        vec![
            node(1, "NL-1", Some(77)),
            node(2, "TR-1", None),
            node(3, "DE-1", Some(78)),
        ],
    );
    let found = CoreApi::plugin_nodes(env.services())
        .await
        .unwrap()
        .unwrap();
    let short: Vec<(&str, Option<&str>, Option<PluginTrouble>)> = found
        .iter()
        .map(|n| (n.name.as_str(), n.plugin.as_deref(), n.trouble))
        .collect();
    assert_eq!(
        short,
        [
            ("NL-1", Some("Default"), None),
            ("TR-1", None, Some(PluginTrouble::NoPlugin)),
            ("DE-1", Some("Запасной"), Some(PluginTrouble::BlockerOff)),
        ]
    );
    assert_eq!(
        plugin_calls(&env),
        ["node_plugins", "plugin_nodes", "node_plugin", "node_plugin"]
    );
    env.finish().await;
}

#[tokio::test]
async fn удаление_клиента_удаляет_его_отчёты() {
    let Some(env) = env(true).await else { return };
    let (client_id, _, user) = trial(&env, 8_018).await;
    env.measures(Some(1), None).await;
    env.kit
        .remna
        .set_torrent_reports(reports(1, 3, user, at(10, 12, 1)));
    env.clock.set(at(10, 12, 30));
    env.poll().await;
    assert_eq!(env.rows().await, 3);
    {
        let mut conn = env.services().store().conn().await.unwrap();
        sqlx::query("UPDATE clients SET deleted_at = now() WHERE id = $1")
            .bind(client_id.0)
            .execute(conn.conn())
            .await
            .unwrap();
        sqlx::query("DELETE FROM torrent_reports WHERE client_id = $1")
            .bind(client_id.0)
            .execute(conn.conn())
            .await
            .unwrap();
    }
    env.kit
        .remna
        .set_torrent_reports(reports(5, 3, user, at(10, 12, 40)));
    env.clock.set(at(10, 13, 0));
    env.poll().await;
    assert_eq!(env.rows().await, 0, "удалённому клиенту отчёты не пишутся");
    env.finish().await;
}
