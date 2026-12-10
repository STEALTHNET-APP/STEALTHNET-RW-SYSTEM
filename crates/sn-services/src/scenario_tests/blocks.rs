use crate::Services;
use crate::alerts::{AlertsUpdate, RouteInput};
use crate::checkout::testkit::{Kit, client, kit_clocked};
use crate::{Clock, FixedClock};
use chrono::{DateTime, Duration, TimeZone, Utc};
use sn_domain::alerts::AlertKind;
use sn_domain::ids::{AdminId, ClientId, RemnaUserId};
use sn_domain::module::ModuleId;
use sn_domain::subscription::Subscription;
use sn_modules::catalog::blocks::{
    self, BlocksModule, DEVICES_TASK, DISABLE, NODES_TASK, NOTIFY, SWEEP_TASK, UNLINK, store,
};
use sn_modules::{CoreApi, Module, ModuleError, NodesReply, OwnPlace, PluginTrouble};
use sn_remnawave::UserStatus;
use sn_remnawave::fake::{Fault, sample_device, sample_user, webhook_body};
use sn_remnawave::models::{NodePlugin, NodeVersions, PluginNode, PluginNodeOs, PluginNodeSystem};
use sn_remnawave::webhook::{events, scopes, sign};
use sn_store::Db;
use std::sync::Arc;
use uuid::Uuid;

const SECRET: &str = "0123456789abcdef0123456789abcdef";
const HOME: &str = "203.0.113.7";
const OFFICE: &str = "198.51.100.24";
const HWID: &str = "3f8ac21d7b604e51";

fn at(day: u32, hour: u32, minute: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, day, hour, minute, 0)
        .unwrap()
}

fn nl() -> Uuid {
    Uuid::from_u128(1)
}

fn tr() -> Uuid {
    Uuid::from_u128(2)
}

fn node(uuid: Uuid, name: &str, connected: bool) -> PluginNode {
    PluginNode {
        uuid,
        name: name.into(),
        address: format!("192.0.2.{}", uuid.as_u128()),
        ips: Vec::new(),
        is_connected: connected,
        is_disabled: false,
        last_status_change: Some(at(9, 8, 0)),
        xray_uptime: 0.0,
        view_position: i64::try_from(uuid.as_u128()).unwrap(),
        active_plugin_uuid: None,
        versions: None,
        system: None,
        config_profile: None,
    }
}

struct Env {
    kit: Kit,
    clock: Arc<FixedClock>,
    admin: AdminId,
}

impl Env {
    fn services(&self) -> &Services {
        &self.kit.services
    }

    async fn switch(&self, on: bool) {
        self.services()
            .modules()
            .set_enabled(self.services().store(), ModuleId::Blocks, on, None)
            .await
            .unwrap();
    }

    async fn run(&self, task: &str) -> Result<(), ModuleError> {
        BlocksModule
            .run_task(&self.services().module_context(), task)
            .await
    }

    fn nodes(&self, list: Vec<PluginNode>) {
        self.kit.remna.set_node_plugins(Vec::new(), list);
    }

    async fn block(&self, address: &str, hours: Option<i64>, nodes: Option<&[Uuid]>) -> i64 {
        let now = self.clock.now();
        let mut conn = self.services().store().conn().await.unwrap();
        store::add_block(
            &mut conn,
            &store::NewBlock {
                address,
                reason: "Перебирает пароли",
                admin: self.admin,
                nodes,
                until: hours.map(|hours| now + Duration::hours(hours)),
            },
            now,
        )
        .await
        .unwrap()
        .unwrap()
    }

    async fn lift(&self, id: i64) {
        let mut conn = self.services().store().conn().await.unwrap();
        assert!(store::lift(&mut conn, id, self.clock.now()).await.unwrap());
    }

    async fn ban(&self, hwid: &str, action: &str) -> i64 {
        let mut conn = self.services().store().conn().await.unwrap();
        store::add_ban(
            &mut conn,
            &store::NewBan {
                hwid,
                title: "",
                action,
                reason: "Общий аккаунт",
                admin: self.admin,
            },
            self.clock.now(),
        )
        .await
        .unwrap()
        .unwrap()
    }

    async fn hits(&self) -> Vec<store::Hit> {
        let mut conn = self.services().store().conn().await.unwrap();
        store::hits(&mut conn).await.unwrap()
    }

    async fn number(&self, sql: &str) -> i64 {
        let mut conn = self.services().store().conn().await.unwrap();
        sqlx::query_scalar(sql)
            .fetch_one(conn.conn())
            .await
            .unwrap()
    }

    async fn actions(&self, client: ClientId) -> Vec<String> {
        let mut conn = self.services().store().conn().await.unwrap();
        sqlx::query_scalar(
            "SELECT a.action FROM audit_log a WHERE a.entity_kind = 'subscription' \
               AND a.entity_id IN (SELECT id FROM subscriptions WHERE client_id = $1) \
               AND a.action LIKE 'subscription.d%' ORDER BY a.id",
        )
        .bind(client.0)
        .fetch_all(conn.conn())
        .await
        .unwrap()
    }

    async fn told(&self, client: ClientId) -> i64 {
        let mut conn = self.services().store().conn().await.unwrap();
        sqlx::query_scalar(
            "SELECT count(*) FROM jobs WHERE kind = 'notify' \
               AND (payload ->> 'client_id')::bigint = $1",
        )
        .bind(client.0)
        .fetch_one(conn.conn())
        .await
        .unwrap()
    }

    fn rules(&self, node: Uuid) -> Vec<(String, u64)> {
        self.kit.remna.firewall(node).into_iter().collect()
    }

    fn addresses(&self, node: Uuid) -> Vec<String> {
        self.kit.remna.firewall(node).into_keys().collect()
    }

    fn sent(&self) -> usize {
        self.calls("execute_node_plugin")
    }

    fn calls(&self, method: &str) -> usize {
        self.kit.remna.calls_of(method).len()
    }

    fn status(&self, user: RemnaUserId) -> UserStatus {
        self.kit.remna.user(user).unwrap().status
    }

    fn plug(&self, user: RemnaUserId, at: DateTime<Utc>) {
        self.kit.remna.add_device(sample_device(user, HWID, at));
    }

    async fn deliver(&self, event: &str, user: RemnaUserId, hwid: &str, happened: DateTime<Utc>) {
        let services = self.services();
        services.set_remna_webhook_secret(Some(SECRET.into()));
        let body = webhook_body(
            scopes::USER_HWID_DEVICES,
            event,
            self.clock.now(),
            serde_json::json!({
                "user": sample_user(user.0, "sn_test"),
                "hwidUserDevice": sample_device(user, hwid, happened),
            }),
        );
        services
            .remna_sync()
            .accept_webhook(Some(&sign(SECRET, &body)), &body)
            .await
            .unwrap();
    }

    async fn finish(self) {
        self.kit.db.cleanup().await;
    }
}

async fn env(enabled: bool) -> Option<Env> {
    let clock = Arc::new(FixedClock::new(at(10, 12, 0)));
    let kit = kit_clocked(vec![Arc::new(BlocksModule)], clock.clone()).await?;
    let admin = crate::scenario_tests::owner(&kit.services).await;
    let env = Env { kit, clock, admin };
    env.switch(enabled).await;
    env.nodes(vec![node(nl(), "NL-1", true), node(tr(), "TR-1", true)]);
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

#[tokio::test]
async fn выключенный_модуль_ничего_не_спрашивает_и_не_хранит() {
    let Some(env) = env(false).await else { return };
    let (client_id, _, user) = trial(&env, 8_101).await;
    let told = env.told(client_id).await;
    let before = env.kit.remna.calls().len();
    env.plug(user, at(10, 11, 0));
    env.deliver(events::HWID_ADDED, user, HWID, at(10, 11, 0))
        .await;
    for task in BlocksModule.cleanup_tasks() {
        env.run(task.name).await.unwrap();
    }
    assert_eq!(
        env.kit.remna.calls().len(),
        before,
        "{:?}",
        env.kit.remna.calls()
    );
    for table in ["ip_blocks", "ip_block_nodes", "device_bans", "device_hits"] {
        assert_eq!(
            env.number(&format!("SELECT count(*) FROM {table}")).await,
            0
        );
    }
    let kinds = env.services().alerts().kinds();
    assert!(!kinds.contains(&AlertKind::Blocks));
    assert_eq!(env.told(client_id).await, told);
    assert!(!ModuleId::Blocks.info().enabled_by_default);
    env.finish().await;
}

#[tokio::test]
async fn включённый_модуль_без_блокировок_не_ходит_в_remnawave() {
    let Some(env) = env(true).await else { return };
    let before = env.kit.remna.calls().len();
    for task in [NODES_TASK, DEVICES_TASK, SWEEP_TASK] {
        env.run(task).await.unwrap();
    }
    assert_eq!(env.kit.remna.calls().len(), before);
    env.finish().await;
}

#[tokio::test]
async fn блокировка_переживает_перезапуск_ноды() {
    let Some(env) = env(true).await else { return };
    env.nodes(vec![
        node(nl(), "NL-1", true),
        node(tr(), "TR-1", false),
        PluginNode {
            is_disabled: true,
            ..node(Uuid::from_u128(3), "DE-1", false)
        },
    ]);
    env.block(HOME, Some(168), None).await;
    env.run(NODES_TASK).await.unwrap();
    assert_eq!(env.rules(nl()), [(HOME.to_string(), 604_800)]);
    assert!(env.rules(tr()).is_empty());
    assert_eq!(env.sent(), 1);

    env.clock.set(at(10, 12, 1));
    env.run(NODES_TASK).await.unwrap();
    let after_second = env.sent();
    env.clock.set(at(10, 12, 2));
    env.run(NODES_TASK).await.unwrap();
    assert_eq!(env.sent(), after_second, "без перемен ноды не трогаем");

    env.kit.remna.restart_plugin_node(nl(), at(10, 12, 3));
    assert!(env.rules(nl()).is_empty());
    env.clock.set(at(10, 12, 4));
    env.run(NODES_TASK).await.unwrap();
    assert_eq!(env.rules(nl()), [(HOME.to_string(), 604_560)]);

    env.kit.remna.restart_plugin_node(tr(), at(10, 13, 0));
    env.clock.set(at(10, 13, 0));
    env.run(NODES_TASK).await.unwrap();
    assert_eq!(env.addresses(tr()), [HOME], "нода вернулась и получила");
    env.finish().await;
}

#[tokio::test]
async fn перезапуск_видно_и_по_времени_работы_ноды() {
    let Some(env) = env(true).await else { return };
    let up = |seconds: f64| PluginNode {
        xray_uptime: seconds,
        ..node(nl(), "NL-1", true)
    };
    env.nodes(vec![up(90_000.0)]);
    env.block(HOME, None, None).await;
    env.run(NODES_TASK).await.unwrap();
    env.clock.set(at(10, 12, 2));
    env.run(NODES_TASK).await.unwrap();
    let sent = env.sent();
    env.kit.remna.restart_plugin_node(nl(), at(9, 8, 0));
    env.nodes(vec![up(20.0)]);
    env.clock.set(at(10, 12, 4));
    env.run(NODES_TASK).await.unwrap();
    assert_eq!(env.sent(), sent + 1);
    assert_eq!(env.rules(nl()), [(HOME.to_string(), 0)]);
    env.finish().await;
}

#[tokio::test]
async fn блокировка_снимается_в_срок_сама() {
    let Some(env) = env(true).await else { return };
    let id = env.block(HOME, Some(1), None).await;
    env.run(NODES_TASK).await.unwrap();
    assert_eq!(
        env.rules(nl()),
        [(HOME.to_string(), 3_600)],
        "срок знает сама нода"
    );
    env.clock.set(at(10, 12, 30));
    env.run(NODES_TASK).await.unwrap();
    let calls = env.kit.remna.calls().len();
    env.clock.set(at(10, 13, 0));
    env.run(NODES_TASK).await.unwrap();
    assert_eq!(env.kit.remna.calls().len(), calls, "снимать уже нечего");
    let mut conn = env.services().store().conn().await.unwrap();
    assert!(
        store::live(&mut conn, at(10, 13, 0))
            .await
            .unwrap()
            .is_empty()
    );
    let lifted: (Option<DateTime<Utc>>, Option<String>) =
        sqlx::query_as("SELECT lifted_at, lift_reason FROM ip_blocks WHERE id = $1")
            .bind(id)
            .fetch_one(conn.conn())
            .await
            .unwrap();
    assert_eq!(lifted, (Some(at(10, 13, 0)), Some(store::BY_TIME.into())));
    drop(conn);
    env.block(HOME, Some(24), None).await;
    env.clock.set(at(26, 12, 0));
    env.run(SWEEP_TASK).await.unwrap();
    assert_eq!(
        env.number("SELECT count(*) FROM ip_blocks").await,
        0,
        "снятые блокировки не хранятся дольше двух недель"
    );
    env.finish().await;
}

#[tokio::test]
async fn сбой_remnawave_не_теряет_и_не_дублирует_блокировку() {
    let Some(env) = env(true).await else { return };
    env.block(HOME, Some(24), None).await;
    env.kit
        .remna
        .fail_on("execute_node_plugin", Fault::Unavailable);
    assert!(env.run(NODES_TASK).await.is_err());
    assert!(env.rules(nl()).is_empty());
    assert_eq!(
        env.number("SELECT count(*) FROM ip_block_nodes WHERE synced_at >= '2026-12-10T12:00:00Z'")
            .await,
        0
    );
    env.kit
        .remna
        .fail_on("execute_node_plugin", Fault::TimeoutAfterApply);
    assert!(env.run(NODES_TASK).await.is_err());
    env.clock.set(at(10, 12, 1));
    env.run(NODES_TASK).await.unwrap();
    assert_eq!(env.addresses(nl()), [HOME]);
    assert_eq!(env.addresses(tr()), [HOME]);
    assert_eq!(env.number("SELECT count(*) FROM ip_blocks").await, 1);
    env.clock.set(at(10, 12, 3));
    env.run(NODES_TASK).await.unwrap();
    let sent = env.sent();
    env.clock.set(at(10, 12, 5));
    env.run(NODES_TASK).await.unwrap();
    assert_eq!(env.sent(), sent);
    let mut conn = env.services().store().conn().await.unwrap();
    let again = store::add_block(
        &mut conn,
        &store::NewBlock {
            address: HOME,
            reason: "",
            admin: env.admin,
            nodes: None,
            until: None,
        },
        at(10, 12, 5),
    )
    .await
    .unwrap();
    assert_eq!(again, None, "один адрес — одна блокировка");
    drop(conn);
    env.finish().await;
}

#[tokio::test]
async fn снятие_доходит_даже_если_ответ_на_первую_отправку_потерялся() {
    let Some(env) = env(true).await else { return };
    let id = env.block(HOME, None, None).await;
    env.kit
        .remna
        .fail_on("execute_node_plugin", Fault::TimeoutAfterApply);
    assert!(env.run(NODES_TASK).await.is_err());
    assert_eq!(env.addresses(nl()), [HOME], "нода команду получила");
    env.lift(id).await;
    env.clock.set(at(10, 12, 1));
    env.run(NODES_TASK).await.unwrap();
    assert!(env.addresses(nl()).is_empty());
    assert!(env.addresses(tr()).is_empty());
    let sent = env.sent();
    env.clock.set(at(10, 12, 20));
    env.run(NODES_TASK).await.unwrap();
    assert_eq!(env.sent(), sent, "снимать больше нечего");
    env.finish().await;
}

#[tokio::test]
async fn выключенный_модуль_снимает_и_то_что_ушло_без_ответа() {
    let Some(env) = env(true).await else { return };
    env.block(HOME, None, None).await;
    env.kit
        .remna
        .fail_on("execute_node_plugin", Fault::TimeoutAfterApply);
    assert!(env.run(NODES_TASK).await.is_err());
    assert_eq!(env.addresses(nl()), [HOME]);
    env.switch(false).await;
    env.run(SWEEP_TASK).await.unwrap();
    assert!(env.addresses(nl()).is_empty());
    assert!(env.addresses(tr()).is_empty());
    assert_eq!(env.number("SELECT count(*) FROM ip_block_nodes").await, 0);
    env.finish().await;
}

#[tokio::test]
async fn снятие_доходит_до_ноды_которой_не_было_в_сети() {
    let Some(env) = env(true).await else { return };
    let id = env.block(HOME, None, None).await;
    env.block(OFFICE, None, None).await;
    env.run(NODES_TASK).await.unwrap();
    env.kit.remna.drop_plugin_node(tr(), at(10, 12, 1));
    env.clock.set(at(10, 12, 2));
    env.lift(id).await;
    env.run(NODES_TASK).await.unwrap();
    assert_eq!(env.addresses(nl()), [OFFICE]);
    assert_eq!(env.addresses(tr()), [OFFICE, HOME].map(String::from));
    env.nodes(vec![
        node(nl(), "NL-1", true),
        PluginNode {
            last_status_change: Some(at(10, 12, 5)),
            ..node(tr(), "TR-1", true)
        },
    ]);
    env.clock.set(at(10, 12, 6));
    env.run(NODES_TASK).await.unwrap();
    assert_eq!(env.addresses(tr()), [OFFICE]);
    env.finish().await;
}

#[tokio::test]
async fn блокировка_на_выбранных_нодах_не_попадает_на_остальные() {
    let Some(env) = env(true).await else { return };
    env.block(HOME, None, Some(&[tr()])).await;
    env.block(OFFICE, None, None).await;
    env.run(NODES_TASK).await.unwrap();
    assert_eq!(env.addresses(nl()), [OFFICE]);
    assert_eq!(env.addresses(tr()), [OFFICE, HOME].map(String::from));
    env.finish().await;
}

#[tokio::test]
async fn выключенный_модуль_снимает_адреса_с_нод() {
    let Some(env) = env(true).await else { return };
    env.block(HOME, None, None).await;
    env.run(NODES_TASK).await.unwrap();
    env.kit.remna.drop_plugin_node(tr(), at(10, 12, 1));
    env.switch(false).await;
    env.clock.set(at(10, 12, 2));
    env.run(SWEEP_TASK).await.unwrap();
    assert!(env.rules(nl()).is_empty());
    assert_eq!(env.addresses(tr()), [HOME]);
    env.nodes(vec![node(nl(), "NL-1", true), node(tr(), "TR-1", true)]);
    env.run(SWEEP_TASK).await.unwrap();
    assert!(env.rules(tr()).is_empty());
    let calls = env.kit.remna.calls().len();
    env.run(SWEEP_TASK).await.unwrap();
    assert_eq!(env.kit.remna.calls().len(), calls, "дальше панель молчит");
    env.switch(true).await;
    env.clock.set(at(10, 12, 10));
    env.run(NODES_TASK).await.unwrap();
    assert_eq!(
        env.addresses(nl()),
        [HOME],
        "список вернулся вместе с модулем"
    );
    env.finish().await;
}

#[tokio::test]
async fn ноду_которая_пропала_навсегда_панель_забывает() {
    let Some(env) = env(true).await else { return };
    env.block(HOME, None, None).await;
    env.run(NODES_TASK).await.unwrap();
    env.nodes(vec![node(nl(), "NL-1", true)]);
    env.clock.set(at(10, 12, 1));
    env.run(NODES_TASK).await.unwrap();
    assert_eq!(env.number("SELECT count(*) FROM ip_block_nodes").await, 1);
    env.kit.remna.drop_plugin_node(nl(), at(10, 12, 2));
    env.switch(false).await;
    env.run(SWEEP_TASK).await.unwrap();
    assert_eq!(env.number("SELECT count(*) FROM ip_block_nodes").await, 1);
    env.clock.set(at(11, 12, 30));
    env.run(SWEEP_TASK).await.unwrap();
    assert_eq!(env.number("SELECT count(*) FROM ip_block_nodes").await, 0);
    env.finish().await;
}

#[tokio::test]
async fn старая_remnawave_и_пауза_ничего_не_ломают() {
    let Some(env) = env(true).await else { return };
    assert!(CoreApi::plugins_supported(env.services()).await.unwrap());
    env.block(HOME, None, None).await;
    let calls = env.kit.remna.calls().len();
    let paused = env
        .services()
        .pause_gate()
        .pause(std::time::Duration::from_millis(10))
        .await;
    for task in [NODES_TASK, DEVICES_TASK, SWEEP_TASK] {
        env.run(task).await.unwrap();
    }
    assert_eq!(env.kit.remna.calls().len(), calls);
    drop(paused);
    env.kit.remna.without_plugins();
    assert!(!CoreApi::plugins_supported(env.services()).await.unwrap());
    env.run(NODES_TASK).await.unwrap();
    assert_eq!(env.number("SELECT count(*) FROM ip_block_nodes").await, 0);
    assert_eq!(
        CoreApi::block_addresses(
            env.services(),
            vec![nl()],
            vec![sn_modules::AddressOrder {
                address: HOME.into(),
                seconds: 60,
            }],
        )
        .await
        .unwrap(),
        NodesReply::Unsupported
    );
    env.finish().await;
}

#[tokio::test]
async fn длинный_список_уходит_пачками() {
    let Some(env) = env(true).await else { return };
    {
        let mut conn = env.services().store().conn().await.unwrap();
        sqlx::query(
            "INSERT INTO ip_blocks (address, admin_id, created_at) \
             SELECT host('2001:db8::'::inet + n), $1, $2 FROM generate_series(1, 450) n",
        )
        .bind(env.admin.0)
        .bind(env.clock.now())
        .execute(conn.conn())
        .await
        .unwrap();
    }
    env.run(NODES_TASK).await.unwrap();
    assert_eq!(env.sent(), 3, "450 адресов на две ноды — три запроса");
    assert_eq!(env.addresses(nl()).len(), 450);
    assert_eq!(env.addresses(tr()).len(), 450);
    env.finish().await;
}

#[tokio::test]
async fn ноды_со_старой_версией_и_ядром_пропускаются() {
    let Some(env) = env(true).await else { return };
    let versions = |node: &str| {
        Some(NodeVersions {
            xray: Some("26.3.27".into()),
            node: Some(node.into()),
        })
    };
    env.nodes(vec![
        PluginNode {
            versions: versions("3.4.1"),
            ..node(nl(), "NL-1", true)
        },
        PluginNode {
            versions: versions("2.6.1"),
            ..node(tr(), "TR-1", true)
        },
        PluginNode {
            versions: versions("3.4.1"),
            system: Some(PluginNodeSystem {
                info: PluginNodeOs {
                    release: "5.4.0-150-generic".into(),
                },
            }),
            ..node(Uuid::from_u128(3), "DE-1", true)
        },
    ]);
    let found = CoreApi::block_nodes(env.services()).await.unwrap();
    let troubles: Vec<(&str, Option<PluginTrouble>)> =
        found.iter().map(|n| (n.name.as_str(), n.trouble)).collect();
    assert_eq!(
        troubles,
        [
            ("NL-1", None),
            ("TR-1", Some(PluginTrouble::OldNode)),
            ("DE-1", Some(PluginTrouble::OldKernel)),
        ]
    );
    env.block(HOME, None, None).await;
    env.run(NODES_TASK).await.unwrap();
    assert_eq!(env.addresses(nl()), [HOME]);
    assert!(env.rules(tr()).is_empty());
    env.finish().await;
}

#[tokio::test]
async fn блокировкам_настройки_плагинов_не_нужны() {
    let Some(env) = env(true).await else { return };
    let plugin = Uuid::from_u128(77);
    env.kit.remna.set_node_plugins(
        vec![NodePlugin {
            uuid: plugin,
            name: "Default".into(),
            plugin_config: None,
        }],
        vec![PluginNode {
            active_plugin_uuid: Some(plugin),
            ..node(nl(), "NL-1", true)
        }],
    );
    assert!(CoreApi::plugins_supported(env.services()).await.unwrap());
    let found = CoreApi::block_nodes(env.services()).await.unwrap();
    assert!(found.iter().all(|n| n.ready()), "{found:?}");
    env.block(HOME, None, None).await;
    env.run(NODES_TASK).await.unwrap();
    assert_eq!(env.addresses(nl()), [HOME]);
    assert!(env.kit.remna.calls_of("node_plugin").is_empty());
    env.finish().await;
}

#[tokio::test]
async fn панель_знает_свои_адреса() {
    let Some(env) = env(true).await else { return };
    env.nodes(vec![PluginNode {
        ips: vec!["198.51.100.7".into(), "2001:db8::7".into()],
        ..node(nl(), "NL-1", true)
    }]);
    let host = |n: u128, remark: &str, address: &str| {
        serde_json::from_value(serde_json::json!({
            "uuid": Uuid::from_u128(n), "remark": remark, "address": address
        }))
        .unwrap()
    };
    env.kit.remna.set_hosts(vec![
        host(1, "Нидерланды", "198.51.100.50"),
        host(2, "По имени", "nl.example.com"),
        host(3, "Турция", "198.51.100.51, 198.51.100.52"),
    ]);
    {
        let mut conn = env.services().store().conn().await.unwrap();
        conn.settings()
            .set_as(
                sn_domain::settings::keys::REMNA_URL,
                &"https://192.0.2.90:8443/",
                None,
            )
            .await
            .unwrap();
    }
    let own = CoreApi::own_places(env.services()).await.unwrap();
    let mut found: Vec<(String, OwnPlace, &str)> = own
        .iter()
        .map(|own| (own.ip.to_string(), own.place, own.name.as_str()))
        .collect();
    found.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(
        found,
        [
            ("192.0.2.1".to_string(), OwnPlace::Node, "NL-1"),
            ("192.0.2.90".to_string(), OwnPlace::Remnawave, ""),
            ("198.51.100.50".to_string(), OwnPlace::Host, "Нидерланды"),
            ("198.51.100.51".to_string(), OwnPlace::Host, "Турция"),
            ("198.51.100.52".to_string(), OwnPlace::Host, "Турция"),
            ("198.51.100.7".to_string(), OwnPlace::Node, "NL-1"),
            ("2001:db8::7".to_string(), OwnPlace::Node, "NL-1"),
        ]
    );
    env.kit.remna.fail_on("hosts", Fault::Unavailable);
    assert!(
        CoreApi::own_places(env.services()).await.is_err(),
        "без списка своих адресов блокировать нельзя"
    );
    env.finish().await;
}

#[tokio::test]
async fn кого_заденет_берётся_из_истории_и_отчётов() {
    let Some(env) = env(true).await else { return };
    let (first, one, _) = trial(&env, 8_111).await;
    let (second, two, _) = trial(&env, 8_112).await;
    let now = env.clock.now();
    let mut conn = env.services().store().conn().await.unwrap();
    sqlx::query(
        "INSERT INTO client_ips (subscription_id, ip, nodes, first_seen_at, last_seen_at) \
         VALUES ($1, $3::text::inet, $4, $5, $5), ($2, $3::text::inet, $4, $6, $6), ($1, $7::text::inet, $4, $6, $6)",
    )
    .bind(one.id.0)
    .bind(two.id.0)
    .bind(HOME)
    .bind(vec![nl()])
    .bind(now - Duration::days(1))
    .bind(now - Duration::days(20))
    .bind(OFFICE)
    .execute(conn.conn())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO torrent_reports (client_id, subscription_id, remna_user_id, node_uuid, node_name, \
             address, blocked, happened_at) VALUES ($1, $2, 1, $3, 'NL-1', $4, true, $5)",
    )
    .bind(second.0)
    .bind(two.id.0)
    .bind(nl())
    .bind(HOME)
    .bind(now - Duration::days(2))
    .execute(conn.conn())
    .await
    .unwrap();
    let since = now - Duration::days(blocks::HISTORY_DAYS);
    let both = store::Sources {
        history: true,
        torrents: true,
    };
    let seen = store::seen_on(&mut conn, HOME, since, both, 5)
        .await
        .unwrap();
    let clients: Vec<i64> = seen.iter().map(|row| row.client_id).collect();
    assert_eq!(clients, [first.0, second.0]);
    assert_eq!(seen[0].total, 2);
    let history = store::Sources {
        torrents: false,
        ..both
    };
    let wanted = [HOME.to_string(), OFFICE.to_string()];
    let counts = store::affected(&mut conn, &wanted, since, history)
        .await
        .unwrap();
    assert_eq!(counts.get(HOME), Some(&1));
    assert_eq!(counts.get(OFFICE), None, "старше двух недель не считается");
    let nothing = store::Sources::default();
    assert!(
        store::seen_on(&mut conn, HOME, since, nothing, 5)
            .await
            .unwrap()
            .is_empty()
    );
    drop(conn);
    env.finish().await;
}

#[tokio::test]
async fn устройство_по_умолчанию_только_отмечается() {
    let Some(env) = env(true).await else { return };
    let (client_id, _, user) = trial(&env, 8_121).await;
    env.ban(HWID, NOTIFY).await;
    env.run(DEVICES_TASK).await.unwrap();
    assert!(env.hits().await.is_empty());
    let told = env.told(client_id).await;
    env.plug(user, at(10, 12, 5));
    env.clock.set(at(10, 12, 6));
    env.deliver(events::HWID_ADDED, user, HWID, at(10, 12, 5))
        .await;
    env.deliver(events::HWID_ADDED, user, "5a1e0c9977e24b10", at(10, 12, 5))
        .await;
    env.run(DEVICES_TASK).await.unwrap();
    let hits = env.hits().await;
    assert_eq!(hits.len(), 1, "{hits:?}");
    assert_eq!(hits[0].client_id, client_id.0);
    assert_eq!(hits[0].state, blocks::DONE);
    assert!(hits[0].present);
    assert_eq!(env.status(user), UserStatus::Active);
    assert_eq!(env.kit.remna.devices(user).len(), 1);
    assert_eq!(env.told(client_id).await, told, "клиенту ничего не пишем");
    assert!(env.actions(client_id).await.is_empty());
    env.clock.set(at(10, 13, 30));
    env.run(DEVICES_TASK).await.unwrap();
    assert_eq!(
        env.hits().await[0].times,
        1,
        "вебхук и проверка — одно и то же"
    );
    env.deliver(events::HWID_DELETED, user, HWID, at(10, 12, 5))
        .await;
    assert!(!env.hits().await[0].present);
    env.finish().await;
}

#[tokio::test]
async fn администраторам_пишут_об_устройстве_не_чаще_раза_в_сутки() {
    let Some(env) = env(true).await else { return };
    let (_, _, user) = trial(&env, 8_122).await;
    let services = env.services();
    env.ban(HWID, NOTIFY).await;
    env.plug(user, at(10, 12, 5));
    env.clock.set(at(10, 12, 6));
    env.run(DEVICES_TASK).await.unwrap();
    assert!(
        services.alerts().collect().await.unwrap().is_empty(),
        "вид уведомлений выключен"
    );
    services
        .alerts()
        .update(
            &AlertsUpdate {
                routes: vec![RouteInput {
                    kind: AlertKind::Blocks,
                    on: true,
                    topic: None,
                }],
            },
            env.admin,
        )
        .await
        .unwrap();
    assert!(
        services.alerts().collect().await.unwrap().is_empty(),
        "о том, что было до включения, не пишем"
    );
    let again = |day: u32, hour: u32| {
        let env = &env;
        async move {
            env.clock.set(at(day, hour, 0));
            env.deliver(events::HWID_ADDED, user, HWID, at(day, hour, 0))
                .await;
            env.run(DEVICES_TASK).await.unwrap();
            env.services().alerts().collect().await.unwrap()
        }
    };
    assert!(again(10, 18).await.is_empty(), "в те же сутки — тишина");
    let got = again(11, 20).await;
    assert_eq!(got.len(), 1, "{got:?}");
    assert_eq!(got[0].kind, AlertKind::Blocks);
    assert!(got[0].html.contains("Устройство из списка блокировок"));
    assert!(got[0].html.contains("iPhone 15 Pro"), "{}", got[0].html);
    assert!(got[0].html.contains("только сообщает"));
    assert!(!got[0].html.contains(HWID), "{}", got[0].html);
    assert_eq!(got[0].path, "/admin/clients/blocks");
    assert!(services.alerts().collect().await.unwrap().is_empty());
    env.finish().await;
}

#[tokio::test]
async fn устройство_отвязывается_сколько_бы_раз_ни_вернулось() {
    let Some(env) = env(true).await else { return };
    let (client_id, _, user) = trial(&env, 8_123).await;
    env.ban(HWID, UNLINK).await;
    for (round, minute) in [(1, 5), (2, 20)] {
        env.plug(user, at(10, 12, minute));
        env.clock.set(at(10, 12, minute + 1));
        env.deliver(events::HWID_ADDED, user, HWID, at(10, 12, minute))
            .await;
        env.run(DEVICES_TASK).await.unwrap();
        assert!(env.kit.remna.devices(user).is_empty(), "раз {round}");
        let hits = env.hits().await;
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].times, round);
        assert_eq!(hits[0].state, blocks::DONE);
        assert!(!hits[0].present);
    }
    assert_eq!(env.status(user), UserStatus::Active, "подписка работает");
    assert_eq!(
        env.actions(client_id).await,
        ["subscription.disconnect_device"; 2]
    );
    env.finish().await;
}

#[tokio::test]
async fn подписка_выключается_и_возвращается_вместе_со_списком() {
    let Some(env) = env(true).await else { return };
    let (client_id, _, user) = trial(&env, 8_124).await;
    let ban = env.ban(HWID, DISABLE).await;
    env.plug(user, at(10, 12, 5));
    env.clock.set(at(10, 13, 6));
    env.run(DEVICES_TASK).await.unwrap();
    assert_eq!(env.status(user), UserStatus::Disabled);
    assert_eq!(env.hits().await[0].state, blocks::OFF);
    env.run(SWEEP_TASK).await.unwrap();
    assert_eq!(env.status(user), UserStatus::Disabled);
    {
        let mut conn = env.services().store().conn().await.unwrap();
        assert!(
            store::remove_ban(&mut conn, ban, env.clock.now())
                .await
                .unwrap()
        );
    }
    env.run(SWEEP_TASK).await.unwrap();
    assert_eq!(env.status(user), UserStatus::Active);
    assert_eq!(
        env.actions(client_id).await,
        ["subscription.device_off", "subscription.device_on"]
    );
    assert_eq!(env.number("SELECT count(*) FROM device_bans").await, 0);
    env.finish().await;
}

#[tokio::test]
async fn выключенный_модуль_возвращает_подписки() {
    let Some(env) = env(true).await else { return };
    let (client_id, _, user) = trial(&env, 8_125).await;
    let told = env.told(client_id).await;
    env.ban(HWID, DISABLE).await;
    env.plug(user, at(10, 12, 5));
    env.clock.set(at(10, 12, 6));
    env.run(DEVICES_TASK).await.unwrap();
    assert_eq!(env.status(user), UserStatus::Disabled);
    env.switch(false).await;
    env.run(SWEEP_TASK).await.unwrap();
    assert_eq!(env.status(user), UserStatus::Active);
    assert_eq!(env.number("SELECT count(*) FROM device_bans").await, 1);
    env.switch(true).await;
    env.clock.set(at(10, 15, 0));
    env.run(DEVICES_TASK).await.unwrap();
    assert_eq!(
        env.status(user),
        UserStatus::Active,
        "включение модуля само никого не отключает"
    );
    assert_eq!(env.told(client_id).await, told);
    env.finish().await;
}

#[tokio::test]
async fn чужое_выключение_и_ручное_включение_модуль_не_трогает() {
    let Some(env) = env(true).await else { return };
    let (_, subscription, user) = trial(&env, 8_126).await;
    let (_, _, other) = trial(&env, 8_127).await;
    let mut off = env.kit.remna.user(user).unwrap();
    off.status = UserStatus::Disabled;
    env.kit.remna.insert_user(off);
    let ban = env.ban(HWID, DISABLE).await;
    env.plug(user, at(10, 12, 5));
    env.plug(other, at(10, 12, 5));
    env.clock.set(at(10, 12, 6));
    env.run(DEVICES_TASK).await.unwrap();
    let hits = env.hits().await;
    let state = |subscription: i64| {
        hits.iter()
            .find(|hit| hit.subscription_id == subscription)
            .map(|hit| hit.state.clone())
            .unwrap()
    };
    assert_eq!(state(subscription.id.0), blocks::DONE);
    assert_eq!(env.status(other), UserStatus::Disabled);
    {
        let mut conn = env.services().store().conn().await.unwrap();
        store::remove_ban(&mut conn, ban, env.clock.now())
            .await
            .unwrap();
    }
    env.run(SWEEP_TASK).await.unwrap();
    assert_eq!(env.status(user), UserStatus::Disabled);
    assert_eq!(env.status(other), UserStatus::Active);
    env.finish().await;
}

#[tokio::test]
async fn сбой_remnawave_не_теряет_и_не_дублирует_меру() {
    let Some(env) = env(true).await else { return };
    let (client_id, _, user) = trial(&env, 8_128).await;
    env.ban(HWID, DISABLE).await;
    env.plug(user, at(10, 12, 5));
    env.clock.set(at(10, 12, 6));
    env.kit.remna.fail_on("disable_user", Fault::Unavailable);
    env.run(DEVICES_TASK).await.unwrap();
    assert_eq!(env.status(user), UserStatus::Active);
    assert_eq!(env.hits().await[0].state, blocks::NEW);
    env.run(DEVICES_TASK).await.unwrap();
    assert_eq!(env.status(user), UserStatus::Disabled);
    assert_eq!(env.hits().await[0].state, blocks::OFF);
    env.run(DEVICES_TASK).await.unwrap();
    assert_eq!(env.actions(client_id).await, ["subscription.device_off"]);
    env.finish().await;
}

#[tokio::test]
async fn недоступная_remnawave_не_мешает_следующей_проверке() {
    let Some(env) = env(true).await else { return };
    let (_, _, user) = trial(&env, 8_129).await;
    env.ban(HWID, NOTIFY).await;
    env.plug(user, at(10, 12, 0));
    env.kit.remna.fail_on("devices_by_hwid", Fault::Unavailable);
    env.run(DEVICES_TASK).await.unwrap();
    assert!(env.hits().await.is_empty());
    env.clock.set(at(10, 12, 2));
    env.run(DEVICES_TASK).await.unwrap();
    assert!(
        env.hits().await.is_empty(),
        "следующая попытка через пять минут"
    );
    env.clock.set(at(10, 12, 6));
    env.run(DEVICES_TASK).await.unwrap();
    assert_eq!(env.hits().await.len(), 1);
    env.finish().await;
}

#[tokio::test]
async fn смена_действия_возвращает_подписку_и_отвязывает_устройство() {
    let Some(env) = env(true).await else { return };
    let (_, _, user) = trial(&env, 8_130).await;
    let ban = env.ban(HWID, DISABLE).await;
    env.plug(user, at(10, 12, 5));
    env.clock.set(at(10, 12, 6));
    env.run(DEVICES_TASK).await.unwrap();
    assert_eq!(env.status(user), UserStatus::Disabled);
    let set = |action: &'static str| {
        let env = &env;
        async move {
            let mut conn = env.services().store().conn().await.unwrap();
            store::set_action(&mut conn, ban, action).await.unwrap();
            drop(conn);
            env.run(SWEEP_TASK).await.unwrap();
            env.run(DEVICES_TASK).await.unwrap();
        }
    };
    set(UNLINK).await;
    assert_eq!(env.status(user), UserStatus::Active);
    assert!(env.kit.remna.devices(user).is_empty());
    assert_eq!(env.hits().await[0].state, blocks::DONE);
    set(NOTIFY).await;
    assert_eq!(env.hits().await[0].state, blocks::DONE);
    assert_eq!(env.status(user), UserStatus::Active);
    env.finish().await;
}

#[tokio::test]
async fn устройства_клиента_видны_с_названием() {
    let Some(env) = env(true).await else { return };
    let (client_id, subscription, user) = trial(&env, 8_131).await;
    env.plug(user, at(10, 12, 5));
    let found = CoreApi::device_list(env.services(), client_id)
        .await
        .unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].hwid, HWID);
    assert_eq!(found[0].subscription_id, subscription.id);
    assert_eq!(found[0].title, "iPhone 15 Pro · iOS 18.1");
    let holders = CoreApi::device_holders(env.services(), HWID).await.unwrap();
    assert_eq!(holders.len(), 1);
    assert_eq!(holders[0].remna_user, user);
    assert!(
        CoreApi::unlink_device(env.services(), subscription.id, HWID)
            .await
            .unwrap()
    );
    assert!(
        !CoreApi::unlink_device(env.services(), subscription.id, HWID)
            .await
            .unwrap()
    );
    env.finish().await;
}
